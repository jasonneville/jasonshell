<script lang="ts">
  import { tick } from 'svelte';
  import {
    aqiLabel, cityLabel, compassPoint, conditionFromCode, conditionLabel, formatLocalTime, formatTemp, formatUpdated, formatWind,
    precipHeadline, sunTile, tempValue, uvLabel, type Units
  } from '../../features/island/weatherModel';
  import { Button, IconButton, Skeleton } from '../../ui';
  import WeatherCityManager from './WeatherCityManager.svelte';
  import WeatherGlyph from './WeatherGlyph.svelte';
  import type { WeatherController } from './weatherController.svelte';
  import { curvePoints, dayLabel, glyphFor, linePath, localIsoAt, percentIn, precipScale, rangeBar, userClock } from './weatherView';

  // Weather tab of the island panel ("ambient sky"): the city pager, the hero (city and local time, temperature,
  // condition line), the next-hour precipitation line, a 12-hour curve, five day ranges and four tiles, with "Updated",
  // the unit toggle and "Cities" in the footer. Everything fits the fixed 380x600 window without scrolling. The sky
  // behind it is painted by the surface. Data comes from the controller (Rust-owned state and forecasts).
  interface Props {
    controller: WeatherController;
    units: Units;
    managerOpen: boolean;
  }
  let { controller, units, managerOpen = $bindable(false) }: Props = $props();

  const uid = $props.id();
  let citiesButton: HTMLButtonElement | null | undefined = $state();
  let addButton: HTMLButtonElement | null | undefined = $state();

  const weather = $derived(controller.state);
  const city = $derived(controller.activeCity);
  const entry = $derived(controller.activeEntry);
  const forecast = $derived(entry?.forecast ?? null);
  const cityIndex = $derived(city ? weather.cities.findIndex((saved) => saved.id === city.id) : -1);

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

    const hours = forecast.hourly.slice(0, 12);
    const temps = hours.map((hour) => tempValue(hour.tempC, units));
    const points = hours.length >= 2 ? curvePoints(temps, hours.map((hour) => hour.time), CURVE_WIDTH, 18, 50) : [];
    const curveLabel = hours.length >= 2 ? `Temperature next 12 hours, from ${t(hours[0].tempC)} to ${t(hours[hours.length - 1].tempC)}` : '';

    const days = forecast.daily.slice(0, 5);
    const weekMin = Math.min(...days.map((day) => day.minC));
    const weekMax = Math.max(...days.map((day) => day.maxC));

    const gust = Number.isFinite(current.gustKmh) ? formatWind(current.gustKmh, units).split(' ')[0] : '';
    const direction = Number.isFinite(current.windDirDeg) ? compassPoint(current.windDirDeg) : '';
    const sun = sunTile(localNow, today.sunrise, today.sunset);
    const uv = Number.isFinite(current.uv) ? Math.round(current.uv) : null;
    const humidity = Number.isFinite(current.humidity) ? Math.round(current.humidity) : null;

    return {
      localTime: formatLocalTime(localNow),
      temp: t(current.tempC),
      conditionText,
      precip: precipHeadline(forecast.minutely, localNow) || 'No precipitation data for the next hour',
      wet: forecast.minutely.slice(0, 4).some((slot) => slot.precipMm >= 0.1),
      bars: Array.from({ length: 4 }, (_, index) => precipScale(forecast.minutely[index]?.precipMm ?? 0)),
      points,
      path: linePath(points),
      curveLabel,
      days: days.map((day, index) => ({
        key: day.date,
        name: dayLabel(day.date, index),
        glyph: glyphFor(conditionFromCode(day.weatherCode), true),
        condition: conditionLabel(conditionFromCode(day.weatherCode), true),
        low: t(day.minC),
        high: t(day.maxC),
        bar: rangeBar(day.minC, day.maxC, weekMin, weekMax),
        now: index === 0 ? percentIn(current.tempC, weekMin, weekMax) : null
      })),
      wind: Number.isFinite(current.windKmh) ? formatWind(current.windKmh, units) : '–',
      direction,
      gust,
      uv: uv === null ? '–' : String(uv),
      uvDetail: uv === null ? '' : uvLabel(uv),
      sun,
      humidity: humidity === null ? '–' : `${humidity}%`,
      aqi: forecast.aqi === null ? '' : `AQI ${forecast.aqi} ${aqiLabel(forecast.aqi)}`,
      updated: formatUpdated(entry?.receivedAt ?? forecast.fetchedAtMs, controller.now)
    };
  });

  const CURVE_WIDTH = 348;
  const banner = $derived(entry?.error && forecast
    ? `${entry.error === 'offline' ? 'Offline' : "Couldn't refresh"} · showing data from ${userClock(entry.receivedAt)}`
    : '');

  function selectCity(index: number, focus = false) {
    const target = weather.cities[index];
    if (!target || target.id === city?.id) return;
    void controller.save((state) => ({ ...state, activeCityId: target.id }));
    if (focus) void tick().then(() => document.getElementById(`${uid}-city-${index}`)?.focus());
  }

  function handleCityKey(event: KeyboardEvent) {
    const last = weather.cities.length - 1;
    const target = event.key === 'ArrowRight' ? Math.min(last, cityIndex + 1)
      : event.key === 'ArrowLeft' ? Math.max(0, cityIndex - 1)
      : event.key === 'Home' ? 0
      : event.key === 'End' ? last
      : null;
    if (target === null) return;
    event.preventDefault();
    selectCity(target, true);
  }

  function setUnits(next: Units) {
    if (next === units) return;
    void controller.save((state) => ({ ...state, units: next }));
  }

  function retry() {
    if (city) controller.ensure(city, true);
  }

  async function closeManager() {
    managerOpen = false;
    await tick();
    (citiesButton ?? addButton)?.focus();
  }

  /** "]" / "[" from the panel: step the shown city (clamped). */
  export function stepCity(delta: -1 | 1) {
    if (managerOpen || cityIndex < 0) return;
    selectCity(Math.max(0, Math.min(weather.cities.length - 1, cityIndex + delta)));
  }
</script>

{#snippet unitToggle()}
  <div class="weather-units" role="group" aria-label="Units">
    <button type="button" aria-pressed={units === 'metric'} onclick={() => setUnits('metric')}>°C</button>
    <button type="button" aria-pressed={units === 'imperial'} onclick={() => setUnits('imperial')}>°F</button>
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
    <div class="weather-pager">
      <IconButton size="sm" label="Previous city" tooltip="" disabled={cityIndex <= 0} onclick={() => stepCity(-1)}>
        <WeatherGlyph name="chevron-left" size={14} />
      </IconButton>
      <div class="weather-city-dots" role="tablist" aria-label="Saved cities" tabindex="-1" onkeydown={handleCityKey}>
        {#each weather.cities as saved, index (saved.id)}
          <button
            type="button"
            class="weather-city-dot"
            role="tab"
            id={`${uid}-city-${index}`}
            aria-selected={saved.id === city?.id}
            aria-label={`${cityLabel(saved)}${saved.id === weather.defaultCityId ? ' (default)' : ''}`}
            tabindex={saved.id === city?.id ? 0 : -1}
            onclick={() => selectCity(index)}
          ></button>
        {/each}
      </div>
      <IconButton size="sm" label="Next city" tooltip="" disabled={cityIndex < 0 || cityIndex >= weather.cities.length - 1} onclick={() => stepCity(1)}>
        <WeatherGlyph name="chevron-right" size={14} />
      </IconButton>
    </div>

    {#if view}
      {#if banner}
        <div class="weather-banner" data-testid="weather-banner" role="status">
          <span class="weather-banner-text">{banner}</span>
          <Button size="sm" onclick={retry}>Retry</Button>
        </div>
      {/if}
      <div class="weather-data">
        <div class="weather-hero">
          <p class="weather-city" data-testid="weather-city">
            {#if city && city.id === weather.defaultCityId}<span class="weather-star" aria-hidden="true">★</span><span class="weather-sr">Default city: </span>{/if}<span class="weather-city-name" title={city ? cityLabel(city) : ''}>{city ? cityLabel(city) : ''}</span>
            {#if view.localTime}<span class="weather-city-time">· {view.localTime}</span>{/if}
          </p>
          <p class="weather-temp" data-testid="weather-temp">{view.temp}</p>
          <p class="weather-condition" data-testid="weather-condition">{view.conditionText}</p>
        </div>

        <div class="weather-precip" data-testid="weather-precip">
          <span class={['weather-precip-dot', view.wet && 'is-wet']} aria-hidden="true"></span>
          <span class="weather-precip-text">{view.precip}</span>
          <span class="weather-precip-bars" aria-hidden="true">
            {#each view.bars as scale, index (index)}
              <i data-testid="weather-precip-bar" class={[scale === 0 && 'is-dry']} style:transform={`scaleY(${Math.max(scale, 0.12).toFixed(3)})`}></i>
            {/each}
          </span>
        </div>

        {#if view.points.length}
          <svg class="weather-curve" viewBox={`0 0 ${CURVE_WIDTH} 70`} role="img" aria-label={view.curveLabel}>
            <path class="weather-curve-area" d={`${view.path} L${view.points.at(-1)?.x.toFixed(1)} 56 L${view.points[0].x.toFixed(1)} 56 Z`} />
            <path class="weather-curve-line" d={view.path} vector-effect="non-scaling-stroke" />
            {#each view.points as point, index (index)}
              {#if point.marked}
                <circle class="weather-curve-dot" cx={point.x} cy={point.y} r="2.5" />
                <text class="weather-curve-temp" x={point.x} y={point.y - 7} text-anchor="middle">{Math.round(point.temp)}°</text>
                <text class="weather-curve-hour" x={point.x} y="68" text-anchor="middle">{point.label}</text>
              {/if}
            {/each}
          </svg>
        {/if}

        <ul class="weather-days" aria-label="5-day forecast">
          {#each view.days as day (day.key)}
            <li class="weather-day" data-testid="weather-day">
              <span class="weather-day-name">{day.name}</span>
              <WeatherGlyph name={day.glyph} size={18} label={day.condition} />
              <span class="weather-day-low">{day.low}</span>
              <span class="weather-day-range" aria-hidden="true">
                <i style:left={`${day.bar.left}%`} style:width={`${day.bar.width}%`}></i>
                {#if day.now !== null}<em data-now-dot style:left={`${day.now}%`}></em>{/if}
              </span>
              <span class="weather-day-high">{day.high}</span>
            </li>
          {/each}
        </ul>

        <div class="weather-tiles">
          <div class="weather-tile" data-testid="weather-tile-wind">
            <span class="weather-tile-key">Wind</span><b>{view.wind}</b><span class="weather-tile-detail">{[view.direction, view.gust ? `gusts ${view.gust}` : ''].filter(Boolean).join(' · ')}</span>
          </div>
          <div class="weather-tile" data-testid="weather-tile-uv">
            <span class="weather-tile-key">UV</span><b>{view.uv}</b><span class="weather-tile-detail">{view.uvDetail}</span>
          </div>
          <div class="weather-tile" data-testid="weather-tile-sun">
            <span class="weather-tile-key">{view.sun.label}</span><b>{view.sun.time || '–'}</b><span class="weather-tile-detail">{view.sun.detail}</span>
          </div>
          <div class="weather-tile" data-testid="weather-tile-humidity">
            <span class="weather-tile-key">Humidity</span><b>{view.humidity}</b><span class="weather-tile-detail">{view.aqi}</span>
          </div>
        </div>
      </div>
    {:else if entry?.error}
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

    <div class="weather-footer">
      {#if view}<span class="weather-updated" data-testid="weather-updated">{view.updated}</span>{:else}<span></span>{/if}
      {@render unitToggle()}
      <Button class="weather-cities" variant="ghost" size="sm" bind:element={citiesButton} onclick={() => { managerOpen = true; }}>Cities</Button>
    </div>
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

  /* ---- city pager */
  .weather-pager {
    align-items: center;
    display: flex;
    gap: var(--js-space-1);
  }

  .weather-pager :global(.js-button) {
    color: var(--js-fg-muted);
  }

  .weather-city-dots {
    align-items: center;
    display: flex;
    flex: 1 1 auto;
    justify-content: center;
  }

  .weather-city-dots:focus {
    outline: none;
  }

  .weather-city-dot {
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--js-radius-full);
    cursor: pointer;
    display: inline-flex;
    height: var(--js-target-min);
    justify-content: center;
    padding: 0;
    width: calc(var(--js-space-4) + var(--js-space-1));
  }

  .weather-city-dot::before {
    background: var(--js-fg-subtle);
    border-radius: var(--js-radius-full);
    content: '';
    height: var(--js-space-1-5);
    opacity: 0.55;
    transition: width var(--js-duration-slow) var(--js-ease-decelerate), opacity var(--js-duration-normal) var(--js-ease-standard);
    width: var(--js-space-1-5);
  }

  .weather-city-dot[aria-selected='true']::before {
    background: var(--js-fg-strong);
    opacity: 1;
    width: var(--js-space-4);
  }

  /* ---- hero */
  .weather-data {
    display: flex;
    flex: 1 1 auto;
    flex-direction: column;
    justify-content: space-between;
    min-height: 0;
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

  .weather-city {
    align-items: baseline;
    color: var(--js-fg-strong);
    display: flex;
    font: var(--js-type-body-strong);
    gap: var(--js-space-1);
    min-width: 0;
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

  /* ---- 12 hour curve */
  .weather-curve {
    display: block;
    flex: 0 0 auto;
    height: auto;
    overflow: visible;
    width: 100%;
  }

  .weather-curve-area {
    fill: var(--island-curve);
    opacity: 0.12;
  }

  .weather-curve-line {
    fill: none;
    stroke: var(--island-curve);
    stroke-linecap: round;
    stroke-linejoin: round;
    stroke-width: 2;
  }

  .weather-curve-dot {
    fill: var(--js-fg-strong);
  }

  .weather-curve-temp,
  .weather-curve-hour {
    font: var(--js-type-caption);
  }

  .weather-curve-temp {
    fill: var(--js-fg);
  }

  .weather-curve-hour {
    fill: var(--js-fg-subtle);
  }

  /* ---- five days */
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
    grid-template-columns: 3rem 1.25rem 2rem minmax(0, 1fr) 2rem;
    height: var(--js-space-6);
  }

  .weather-day:first-child {
    border-top: 0;
  }

  .weather-day-name {
    color: var(--js-fg);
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
    /* Uneven columns: UV is short; wind ("SW · gusts 24") and the sun ("Sunset 4:18 PM") carry the longest lines. */
    grid-template-columns: minmax(0, 1.08fr) minmax(0, 0.8fr) minmax(0, 1.04fr) minmax(0, 1.08fr);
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
    color: var(--js-fg-muted);
    min-height: var(--js-leading-caption);
  }

  /* ---- footer */
  .weather-footer {
    align-items: center;
    display: flex;
    gap: var(--js-space-2);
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
    .weather-city-dot::before {
      background: CanvasText;
    }

    .weather-city-dot[aria-selected='true']::before {
      background: Highlight;
    }

    .weather-temp,
    .weather-city,
    .weather-condition,
    .weather-tile {
      color: CanvasText;
    }

    .weather-curve-line {
      stroke: CanvasText;
    }

    .weather-curve-area {
      display: none;
    }

    .weather-curve-temp,
    .weather-curve-hour,
    .weather-curve-dot {
      fill: CanvasText;
    }

    .weather-day-range i,
    .weather-precip-bars i,
    .weather-precip-dot.is-wet {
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
