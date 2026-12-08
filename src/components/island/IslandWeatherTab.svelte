<script lang="ts">
  import { tick } from 'svelte';
  import type { PanelLayout } from '../../features/island/panelLayout';
  import {
    aqiLabel, aqiLevel, cityLabel, compassPoint, conditionFromCode, conditionLabel, dewPointC, feelsLabel, formatLocalTime,
    formatTemp, formatUpdated, formatWind, precipHeadline, sunTile, uvLabel, type Units
  } from '../../features/island/weatherModel';
  import { availableMetrics, metricSummary, type MetricId } from '../../features/island/weatherMetrics';
  import { Button, Skeleton } from '../../ui';
  import WeatherCityManager from './WeatherCityManager.svelte';
  import WeatherCityPicker from './WeatherCityPicker.svelte';
  import WeatherGlyph from './WeatherGlyph.svelte';
  import WeatherGraph from './WeatherGraph.svelte';
  import WeatherHourStrip from './WeatherHourStrip.svelte';
  import WeatherMetricCarousel from './WeatherMetricCarousel.svelte';
  import type { WeatherCity, WeatherController } from './weatherController.svelte';
  import { dayLabel, glyphFor, localIsoAt, percentIn, precipScale, rangeBar, userClock } from './weatherView';

  // Weather tab of the island panel ("ambient sky", V3 layout). The panel measures itself and passes `layout`
  // (src/features/island/panelLayout.ts): compact and medium are one column (city button and local time, hero, next-hour
  // precipitation, the metric carousel over the interactive 24 hour graph, 5 to 7 day rows, 4 or 6 tiles); wide is two
  // columns (hero, day rows and 3x2 tiles | metric carousel, graph, "Next 24 h" summary and the hour strip). The same
  // elements are reused across tiers (CSS moves them), so a resize never remounts the graph. Everything fits the window at
  // every size without scrolling; "Updated" and the unit toggle sit in the footer. Data comes from the controller.
  interface Props {
    controller: WeatherController;
    units: Units;
    layout: PanelLayout;
    managerOpen: boolean;
    pickerOpen?: boolean;
    /** The graph metric and the graph's keyboard cursor: UI state the panel resets on every open. */
    metric?: MetricId;
    cursor?: number | null;
  }
  let {
    controller, units, layout, managerOpen = $bindable(false), pickerOpen = $bindable(false), metric = $bindable('temp'),
    cursor = $bindable(null)
  }: Props = $props();

  const uid = $props.id();
  const graphId = `${uid}-graph`;
  let cityButton: HTMLButtonElement | null | undefined = $state();
  let citiesButton: HTMLButtonElement | null | undefined = $state();
  let addButton: HTMLButtonElement | null | undefined = $state();

  const weather = $derived(controller.state);
  const city = $derived(controller.activeCity);
  const entry = $derived(controller.activeEntry);
  const forecast = $derived(entry?.forecast ?? null);
  const cityIndex = $derived(city ? weather.cities.findIndex((saved) => saved.id === city.id) : -1);
  const wide = $derived(layout.tier === 'wide');

  const hours = $derived(forecast?.hourly.slice(0, 24) ?? []);
  const metrics = $derived(availableMetrics(hours));
  /** The chosen metric, or Temperature when this forecast cannot draw it (no air quality). */
  const shownMetric = $derived<MetricId>(metrics.includes(metric) ? metric : 'temp');

  const t = (celsius: number) => (Number.isFinite(celsius) ? formatTemp(celsius, units) : '');
  const view = $derived.by(() => {
    if (!forecast) return null;
    const { current } = forecast;
    const localNow = localIsoAt(controller.now, forecast.utcOffsetSeconds);
    const condition = conditionFromCode(current.weatherCode);
    const today = forecast.daily[0];
    const conditionText = [
      conditionLabel(condition, current.isDay),
      Number.isFinite(current.feelsC) ? `Feels ${t(current.feelsC)}` : '',
      `H ${t(today.maxC)} L ${t(today.minC)}`
    ].filter(Boolean).join(' · ');

    const days = forecast.daily.slice(0, layout.dayRows);
    const weekMin = Math.min(...days.map((day) => day.minC));
    const weekMax = Math.max(...days.map((day) => day.maxC));

    const gust = Number.isFinite(current.gustKmh) ? formatWind(current.gustKmh, units).split(' ')[0] : '';
    const direction = Number.isFinite(current.windDirDeg) ? compassPoint(current.windDirDeg) : '';
    const sun = sunTile(localNow, today.sunrise, today.sunset);
    const uv = Number.isFinite(current.uv) ? Math.round(current.uv) : null;
    const humidity = Number.isFinite(current.humidity) ? Math.round(current.humidity) : null;
    const dew = dewPointC(current.tempC, current.humidity);
    const aqi = forecast.aqi;

    return {
      localTime: formatLocalTime(localNow),
      temp: t(current.tempC),
      conditionText,
      precip: precipHeadline(forecast.minutely, localNow) || 'No precipitation data for the next hour',
      wet: forecast.minutely.slice(0, 4).some((slot) => slot.precipMm >= 0.1),
      bars: Array.from({ length: 4 }, (_, index) => precipScale(forecast.minutely[index]?.precipMm ?? 0)),
      days: days.map((day, index) => ({
        key: day.date,
        name: dayLabel(day.date, index),
        glyph: glyphFor(conditionFromCode(day.weatherCode), true),
        condition: conditionLabel(conditionFromCode(day.weatherCode), true),
        chance: day.precipProbMax !== null && Number.isFinite(day.precipProbMax) && day.precipProbMax >= 20 ? `${Math.round(day.precipProbMax)}%` : '',
        low: t(day.minC),
        high: t(day.maxC),
        bar: rangeBar(day.minC, day.maxC, weekMin, weekMax),
        now: index === 0 ? percentIn(current.tempC, weekMin, weekMax) : null
      })),
      wind: Number.isFinite(current.windKmh) ? formatWind(current.windKmh, units) : '–',
      windDetail: [direction, gust ? `gusts ${gust}` : ''].filter(Boolean).join(' · '),
      uv: uv === null ? '–' : String(uv),
      uvDetail: uv === null ? '' : uvLabel(uv),
      sun,
      humidity: humidity === null ? '–' : `${humidity}%`,
      humidityDetail: layout.tiles === 4
        ? (aqi === null ? '' : `AQI ${aqi} ${aqiLabel(aqi)}`)
        : (dew === null ? '' : `Dew point ${t(dew)}`),
      aqi: aqi === null ? '–' : String(Math.round(aqi)),
      aqiDetail: aqi === null ? '' : aqiLabel(aqi),
      aqiLevel: aqi === null ? null : aqiLevel(aqi),
      feels: Number.isFinite(current.feelsC) ? t(current.feelsC) : '–',
      feelsDetail: feelsLabel(current.tempC, current.feelsC, units),
      updated: formatUpdated(entry?.receivedAt ?? forecast.fetchedAtMs, controller.now)
    };
  });

  const summary = $derived(hours.length ? `Next 24 h: ${metricSummary(shownMetric, hours, units)}.` : '');
  const stripHours = $derived(hours.slice(1, 1 + 8 * layout.hourStripRows));
  const tileColumns = $derived(layout.tileColumns === 4
    // Uneven columns: UV is short; wind ("SW · gusts 24") and the sun ("Sunset 4:18 PM") carry the longest lines.
    ? 'minmax(0, 1.08fr) minmax(0, 0.8fr) minmax(0, 1.04fr) minmax(0, 1.08fr)'
    : `repeat(${layout.tileColumns}, minmax(0, 1fr))`);

  const banner = $derived(entry?.error && forecast
    ? `${entry.error === 'offline' ? 'Offline' : "Couldn't refresh"} · showing data from ${userClock(entry.receivedAt)}`
    : '');

  function selectCity(index: number) {
    const target = weather.cities[index];
    if (!target || target.id === city?.id) return;
    void controller.save((state) => ({ ...state, activeCityId: target.id }));
  }

  async function focusCityButton() {
    await tick();
    (cityButton ?? citiesButton ?? addButton)?.focus();
  }

  /** Close the "Saved cities" picker and return focus to the city button (also the panel's Escape fallback). */
  export function closePicker() {
    pickerOpen = false;
    void focusCityButton();
  }

  // With no cities left the picker has nothing to show (and its markup is gone): drop it, so it never pops back.
  $effect(() => {
    if (weather.cities.length === 0 && pickerOpen) pickerOpen = false;
  });

  function pickCity(target: WeatherCity) {
    pickerOpen = false;
    if (target.id !== city?.id) void controller.save((state) => ({ ...state, activeCityId: target.id }));
    void focusCityButton();
  }

  function openManagerFromPicker() {
    pickerOpen = false;
    managerOpen = true;
  }

  function setUnits(next: Units) {
    if (next === units) return;
    void controller.save((state) => ({ ...state, units: next }));
  }

  function retry() {
    if (city) controller.ensure(city, true);
  }

  function closeManager() {
    managerOpen = false;
    void focusCityButton();
  }

  /** "]" / "[" from the panel: step the shown city (clamped); a no-op while the picker or the manager is open. */
  export function stepCity(delta: -1 | 1) {
    if (managerOpen || pickerOpen || cityIndex < 0) return;
    selectCity(Math.max(0, Math.min(weather.cities.length - 1, cityIndex + delta)));
  }
</script>

{#snippet unitToggle()}
  <div class="weather-units" role="group" aria-label="Units">
    <button type="button" aria-pressed={units === 'metric'} onclick={() => setUnits('metric')}>°C</button>
    <button type="button" aria-pressed={units === 'imperial'} onclick={() => setUnits('imperial')}>°F</button>
  </div>
{/snippet}

{#snippet cityLine()}
  <p class="weather-city" data-testid="weather-city">
    {#if city && city.id === weather.defaultCityId}<span class="weather-star" aria-hidden="true">★</span><span class="weather-sr">Default city: </span>{/if}<button
      type="button"
      class="weather-city-button"
      aria-haspopup="dialog"
      aria-expanded={pickerOpen}
      aria-label={`${city ? cityLabel(city) : ''}. Change city`}
      bind:this={cityButton}
      onclick={() => { pickerOpen = true; }}
    ><span class="weather-city-name">{city ? cityLabel(city) : ''}</span><WeatherGlyph name="down" size={12} /></button>
    {#if view?.localTime}<span class="weather-city-time">· {view.localTime}</span>{/if}
  </p>
{/snippet}

{#snippet tile(id: string, key: string, value: string, detail: string, level: string | null = null)}
  <div class="weather-tile" data-testid={`weather-tile-${id}`}>
    <span class="weather-tile-key">{key}</span><b>{value}</b><span class="weather-tile-detail">{#if level}<span class="weather-aqi-dot" data-aqi-level={level} aria-hidden="true"></span>{/if}{detail}</span>
  </div>
{/snippet}

<div class="weather-tab">
  {#if weather.cities.length === 0}
    <div class="weather-empty" data-testid="weather-empty">
      <WeatherGlyph name="partly" size={40} />
      <h3 class="weather-empty-title">No cities yet</h3>
      <p class="weather-empty-text">Search for a city by name to see its forecast here. You can save up to ten and star one as the default.</p>
      <Button variant="primary" bind:element={addButton} onclick={() => { managerOpen = true; }}>Add a city</Button>
    </div>
    <div class="weather-footer">
      <span></span>
      {@render unitToggle()}
      <Button class="weather-cities" variant="ghost" size="sm" bind:element={citiesButton} onclick={() => { managerOpen = true; }}>Cities</Button>
    </div>
  {:else}
    <div class="weather-main" inert={pickerOpen}>
      {#if view}
        {#if banner}
          <div class="weather-banner" data-testid="weather-banner" role="status">
            <span class="weather-banner-text">{banner}</span>
            <Button size="sm" onclick={retry}>Retry</Button>
          </div>
        {/if}
        <div class="weather-data" style:--weather-hero-width={layout.heroWidth === null ? undefined : `${layout.heroWidth}px`}>
          <div class="weather-col weather-col-main">
            <div class="weather-hero">
              {@render cityLine()}
              <p class="weather-temp" data-testid="weather-temp">{view.temp}</p>
              <p class="weather-condition" data-testid="weather-condition">{view.conditionText}</p>
            </div>

            {#if !wide}
              <div class="weather-precip" data-testid="weather-precip">
                <span class={['weather-precip-dot', view.wet && 'is-wet']} aria-hidden="true"></span>
                <span class="weather-precip-text">{view.precip}</span>
                <span class="weather-precip-bars" aria-hidden="true">
                  {#each view.bars as scale, index (index)}
                    <i data-testid="weather-precip-bar" class={[scale === 0 && 'is-dry']} style:transform={`scaleY(${Math.max(scale, 0.12).toFixed(3)})`}></i>
                  {/each}
                </span>
              </div>
            {/if}

            <ul class="weather-days" aria-label={`${view.days.length}-day forecast`}>
              {#each view.days as day (day.key)}
                <li class="weather-day" data-testid="weather-day">
                  <span class="weather-day-name">{day.name}</span>
                  <WeatherGlyph name={day.glyph} size={18} label={day.condition} />
                  <span class="weather-day-chance">{#if day.chance}<WeatherGlyph name="drop" size={10} />{day.chance}{/if}</span>
                  <span class="weather-day-low">{day.low}</span>
                  <span class="weather-day-range" aria-hidden="true">
                    <i style:left={`${day.bar.left}%`} style:width={`${day.bar.width}%`}></i>
                    {#if day.now !== null}<em data-now-dot style:left={`${day.now}%`}></em>{/if}
                  </span>
                  <span class="weather-day-high">{day.high}</span>
                </li>
              {/each}
            </ul>

            <div class="weather-tiles" style:grid-template-columns={tileColumns}>
              {@render tile('wind', 'Wind', view.wind, view.windDetail)}
              {@render tile('uv', 'UV', view.uv, view.uvDetail)}
              {@render tile('sun', view.sun.label, view.sun.time || '–', view.sun.detail)}
              {@render tile('humidity', 'Humidity', view.humidity, view.humidityDetail)}
              {#if layout.tiles === 6}
                {@render tile('aqi', 'Air quality', view.aqi, view.aqiDetail, view.aqiLevel)}
                {@render tile('feels', 'Feels like', view.feels, view.feelsDetail)}
              {/if}
            </div>
          </div>

          <div class="weather-col weather-col-graph">
            {#if hours.length}
              <div class="weather-graph-stack">
                <WeatherMetricCarousel {metrics} bind:metric={() => shownMetric, (next) => { metric = next; }} controls={graphId} idPrefix={uid} />
                <WeatherGraph
                  id={graphId}
                  {hours}
                  metric={shownMetric}
                  {units}
                  width={layout.graphWidth}
                  height={layout.graphHeight}
                  axisEvery={layout.axisEvery}
                  tickEvery={layout.tickEvery}
                  bind:cursor
                />
              </div>
              {#if wide}
                <p class="weather-summary" data-testid="weather-summary">{summary}</p>
                {#if stripHours.length}<WeatherHourStrip hours={stripHours} {units} />{/if}
              {/if}
            {/if}
          </div>
        </div>
      {:else}
        {@render cityLine()}
        {#if entry?.error}
          <div class="weather-error" data-testid="weather-error" role="alert">
            <WeatherGlyph name="offline" size={20} />
            <p class="weather-error-title">Weather unavailable</p>
            <p class="weather-error-text">{entry.error === 'offline' ? 'The weather service could not be reached.' : 'The weather service did not answer properly.'} Your cities are kept.</p>
            <Button size="sm" onclick={retry}>Retry</Button>
          </div>
        {:else}
          <div class="weather-loading" data-testid="weather-loading">
            <span class="weather-sr" role="status">Loading the forecast</span>
            <Skeleton class="weather-loading-hero" lines={2} height="16px" />
            <Skeleton class="weather-loading-block" lines={1} height="72px" />
            <Skeleton class="weather-loading-rows" lines={5} height="14px" />
          </div>
        {/if}
      {/if}

      <div class="weather-footer">
        {#if view}<span class="weather-updated" data-testid="weather-updated">{view.updated}</span>{:else}<span></span>{/if}
        {@render unitToggle()}
      </div>
    </div>

    {#if pickerOpen}
      <WeatherCityPicker {controller} {units} onpick={pickCity} onclose={closePicker} onmanage={openManagerFromPicker} />
    {/if}
  {/if}

  {#if managerOpen}
    <WeatherCityManager {controller} onclose={closeManager} />
  {/if}
</div>

<style>
  .weather-tab {
    display: flex;
    flex-direction: column;
    gap: var(--js-space-2);
    height: 100%;
    min-height: 0;
  }

  .weather-sr {
    clip-path: inset(50%);
    height: 1px;
    overflow: hidden;
    position: absolute;
    white-space: nowrap;
    width: 1px;
  }

  /* The content behind the city picker; inert while it is open. Its children stay flex items of the tab. */
  .weather-main {
    display: contents;
  }

  /* ---- city line: the city button (opens "Saved cities") and its local time */
  .weather-city {
    align-items: center;
    align-self: center;
    color: var(--js-fg-strong);
    display: flex;
    font: var(--js-type-body-strong);
    gap: var(--js-space-1);
    justify-content: center;
    margin: 0;
    max-width: 100%;
    min-width: 0;
  }

  .weather-city-button {
    align-items: center;
    background: transparent;
    border: 1px solid transparent;
    border-radius: var(--js-radius-sm);
    color: inherit;
    cursor: pointer;
    display: inline-flex;
    font: inherit;
    gap: var(--js-space-1);
    min-height: var(--js-control-md);
    min-width: 0;
    padding: 0 var(--js-space-1-5);
  }

  .weather-city-button:hover,
  .weather-city-button[aria-expanded='true'] {
    background: var(--js-fill-hover);
  }

  .weather-city-button:focus-visible {
    outline: 2px solid var(--js-stroke-focus);
    outline-offset: 1px;
  }

  .weather-city-button :global(.weather-glyph) {
    color: var(--js-fg-muted);
    flex: 0 0 auto;
  }

  /* ---- layout: one column below the wide tier (the two column wrappers dissolve and `order` interleaves their
     children: hero, next hour, graph, days, tiles); two columns from the wide tier on (V3 mockup). */
  .weather-data {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    gap: var(--js-space-1-5);
    justify-content: space-between;
    min-height: 0;
  }

  .weather-col {
    display: contents;
  }

  .weather-hero { order: 1; }
  .weather-precip { order: 2; }
  .weather-col-graph > :global(*) { order: 3; }
  .weather-days { order: 4; }
  .weather-tiles { order: 5; }

  @container island (min-width: 678px) {
    .weather-data {
      column-gap: 14px;
      display: grid;
      grid-template-columns: var(--weather-hero-width, 44%) minmax(0, 1fr);
    }

    .weather-col {
      display: flex;
      flex-direction: column;
      gap: var(--js-space-2);
      min-height: 0;
      min-width: 0;
    }

    .weather-col-main {
      justify-content: space-between;
    }

    .weather-col-graph {
      border-left: 1px solid var(--js-stroke-soft);
      justify-content: flex-start;
      padding-left: 14px;
    }
  }

  .weather-graph-stack {
    display: grid;
    gap: var(--js-space-1);
    grid-template-columns: minmax(0, 1fr);
    min-width: 0;
  }

  .weather-summary {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    margin: 0;
  }

  .weather-hero {
    display: grid;
    justify-items: center;
    text-align: center;
  }

  .weather-hero p {
    margin: 0;
    max-width: 100%;
  }

  .weather-star {
    color: #ffd54f;
    font: var(--js-type-caption);
  }

  .weather-city-name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .weather-city-time {
    color: var(--js-fg-muted);
    flex: 0 0 auto;
    font: var(--js-type-caption);
  }

  .weather-temp {
    color: var(--js-fg-strong);
    font-size: calc(var(--js-text-display) * 1.75);
    font-variant-numeric: tabular-nums;
    font-weight: 200;
    letter-spacing: -0.02em;
    line-height: 1.05;
  }

  .weather-condition {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
  }

  /* ---- next hour */
  .weather-precip {
    align-items: center;
    color: var(--js-fg);
    display: flex;
    font: var(--js-type-caption);
    gap: var(--js-space-2);
    min-width: 0;
  }

  .weather-precip-dot {
    background: var(--js-fg-subtle);
    border-radius: var(--js-radius-full);
    flex: 0 0 auto;
    height: var(--js-space-1-5);
    width: var(--js-space-1-5);
  }

  .weather-precip-dot.is-wet {
    background: var(--island-rain);
  }

  .weather-precip-text {
    flex: 1 1 auto;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .weather-precip-bars {
    align-items: flex-end;
    display: flex;
    flex: 0 0 auto;
    gap: var(--js-space-0-5);
    height: var(--js-space-5);
  }

  .weather-precip-bars i {
    background: var(--island-rain);
    border-radius: var(--js-radius-sm) var(--js-radius-sm) 0 0;
    height: 100%;
    transform-origin: 50% 100%;
    width: var(--js-space-2);
  }

  .weather-precip-bars i.is-dry {
    background: var(--js-fill-control);
  }

  /* ---- day rows: name, condition, peak chance (20% or more), low, range bar (with now on today), high */
  .weather-days {
    display: grid;
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .weather-day {
    align-items: center;
    border-top: 1px solid var(--js-stroke-soft);
    column-gap: var(--js-space-2);
    display: grid;
    font: var(--js-type-caption);
    grid-template-columns: 2.6rem 1.125rem 2.4rem 2rem minmax(0, 1fr) 2rem;
    height: var(--js-space-6);
  }

  .weather-day:first-child {
    border-top: 0;
  }

  .weather-day-name {
    color: var(--js-fg);
  }

  .weather-day-chance {
    align-items: center;
    color: var(--js-fg-muted);
    display: inline-flex;
    font-variant-numeric: tabular-nums;
    gap: var(--js-space-0-5);
    min-width: 0;
  }

  .weather-day-low {
    color: var(--js-fg-muted);
    font-variant-numeric: tabular-nums;
    text-align: end;
  }

  .weather-day-high {
    color: var(--js-fg-strong);
    font-variant-numeric: tabular-nums;
    font-weight: var(--js-weight-semibold);
  }

  .weather-day-range {
    background: var(--js-fill-control);
    border-radius: var(--js-radius-full);
    display: block;
    height: var(--js-space-1);
    position: relative;
  }

  .weather-day-range i {
    background: var(--island-curve);
    border-radius: var(--js-radius-full);
    bottom: 0;
    position: absolute;
    top: 0;
  }

  .weather-day-range em {
    background: var(--js-fg-strong);
    border: 2px solid var(--island-sky-base, var(--js-surface-flyout));
    border-radius: var(--js-radius-full);
    box-sizing: content-box;
    height: var(--js-space-1-5);
    position: absolute;
    top: 50%;
    transform: translate(-50%, -50%);
    width: var(--js-space-1-5);
  }

  /* ---- tiles */
  .weather-tiles {
    display: grid;
    gap: var(--js-space-1);
  }

  .weather-tile {
    background: var(--js-fill-subtle);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-md);
    color: var(--js-fg-strong);
    display: grid;
    min-width: 0;
    padding: var(--js-space-1) var(--js-space-1-5);
    text-align: start;
  }

  .weather-tile-key,
  .weather-tile-detail {
    font: var(--js-type-caption);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .weather-tile-key {
    color: var(--js-fg-subtle);
  }

  .weather-tile b {
    font: var(--js-type-body-strong);
    font-variant-numeric: tabular-nums;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .weather-tile-detail {
    align-items: center;
    color: var(--js-fg-muted);
    display: flex;
    gap: var(--js-space-1);
    min-height: var(--js-leading-caption);
  }

  /* AQI level dot: always beside the category text, never colour alone. */
  /* The status tokens are light-dark() pairs; the sky behind the tiles is always dark, so the dot resolves the dark ones. */
  .weather-aqi-dot {
    border-radius: var(--js-radius-full);
    color-scheme: dark;
    flex: 0 0 auto;
    height: 7px;
    width: 7px;
  }

  .weather-aqi-dot[data-aqi-level='good'] { background: var(--js-status-success); }
  .weather-aqi-dot[data-aqi-level='moderate'] { background: var(--js-status-warning); }
  .weather-aqi-dot[data-aqi-level='sensitive'] { background: color-mix(in oklch, var(--js-status-warning), var(--js-status-error)); }
  .weather-aqi-dot[data-aqi-level='unhealthy'] { background: var(--js-status-error); }

  /* ---- footer */
  /* The right padding keeps the unit toggle clear of the panel's resize grip in the bottom-right corner. */
  .weather-footer {
    align-items: center;
    display: flex;
    flex: 0 0 auto;
    gap: var(--js-space-2);
    padding-inline-end: 18px;
  }

  .weather-updated {
    color: var(--js-fg-subtle);
    flex: 1 1 auto;
    font: var(--js-type-caption);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .weather-footer > span:empty {
    flex: 1 1 auto;
  }

  .weather-units {
    background: var(--js-fill-subtle);
    border: 1px solid var(--js-stroke-soft);
    border-radius: var(--js-radius-full);
    display: inline-flex;
    padding: var(--js-space-0-5);
  }

  .weather-units button {
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-full);
    color: var(--js-fg-muted);
    cursor: pointer;
    font: var(--js-type-caption);
    min-height: calc(var(--js-target-min) - var(--js-space-1));
    min-width: calc(var(--js-space-8) + var(--js-space-1));
    padding: 0 var(--js-space-2);
  }

  .weather-units button[aria-pressed='true'] {
    background: var(--js-fill-pressed);
    color: var(--js-fg-strong);
    font-weight: var(--js-weight-semibold);
  }

  .weather-footer :global(.weather-cities) {
    color: var(--js-fg-muted);
  }

  /* ---- states */
  .weather-banner {
    align-items: center;
    background: rgb(245 191 92 / 0.12);
    border: 1px solid rgb(245 191 92 / 0.4);
    border-radius: var(--js-radius-md);
    color: var(--island-warn-text);
    display: flex;
    font: var(--js-type-caption);
    gap: var(--js-space-2);
    padding: var(--js-space-1) var(--js-space-1) var(--js-space-1) var(--js-space-2);
  }

  .weather-banner-text {
    flex: 1 1 auto;
    min-width: 0;
  }

  .weather-error,
  .weather-empty {
    align-content: center;
    display: grid;
    flex: 1 1 auto;
    gap: var(--js-space-2);
    justify-items: center;
    padding: var(--js-space-6) var(--js-space-4);
    text-align: center;
  }

  .weather-error p,
  .weather-empty p,
  .weather-empty-title {
    margin: 0;
  }

  .weather-error-title,
  .weather-empty-title {
    color: var(--js-fg-strong);
    font: var(--js-type-body-strong);
  }

  .weather-error-text,
  .weather-empty-text {
    color: var(--js-fg-muted);
    font: var(--js-type-caption);
    max-width: 18rem;
  }

  .weather-error :global(.weather-glyph) {
    color: var(--js-fg-danger);
  }

  .weather-empty :global(.weather-glyph) {
    color: var(--js-fg-muted);
    margin-block-end: var(--js-space-1);
  }

  .weather-loading {
    display: grid;
    flex: 1 1 auto;
    gap: var(--js-space-4);
    align-content: start;
    padding-block-start: var(--js-space-4);
  }

  .weather-loading :global(.weather-loading-hero) {
    justify-items: center;
    margin-inline: var(--js-space-8);
  }

  @media (forced-colors: active) {
    .weather-city-button {
      border-color: CanvasText;
    }

    .weather-temp,
    .weather-city,
    .weather-condition,
    .weather-tile {
      color: CanvasText;
    }

    .weather-col-graph {
      border-color: CanvasText;
    }

    .weather-day-range i,
    .weather-precip-bars i,
    .weather-precip-dot.is-wet,
    .weather-aqi-dot {
      background: CanvasText;
      forced-color-adjust: none;
    }

    .weather-units button[aria-pressed='true'] {
      background: Highlight;
      color: HighlightText;
      forced-color-adjust: none;
    }
  }
</style>
