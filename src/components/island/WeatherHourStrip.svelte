<script lang="ts">
  import { conditionFromCode, conditionLabel, formatTemp, type Units } from '../../features/island/weatherModel';
  import type { MetricHour } from '../../features/island/weatherMetrics';
  import WeatherGlyph from './WeatherGlyph.svelte';
  import { glyphFor, hourLabel } from './weatherView';

  // Hourly strip of the wide Weather layout (V3 mockup hourStrip): the coming hours in rows of eight, each with its time,
  // condition glyph, temperature and the chance of precipitation when it is 20% or more.
  interface Props {
    /** The hours to show, starting at the next hour. */
    hours: readonly MetricHour[];
    units: Units;
  }
  let { hours, units }: Props = $props();

  const items = $derived(hours.map((hour, index) => {
    const condition = conditionFromCode(hour.weatherCode);
    const chance = Number.isFinite(hour.precipProb) ? Math.round(hour.precipProb) : 0;
    return {
      // Index and time: a DST fall-back day repeats a local hour.
      key: `${index}-${hour.time}`,
      time: hourLabel(hour.time),
      glyph: glyphFor(condition, hour.isDay !== false),
      condition: conditionLabel(condition, hour.isDay !== false),
      temp: Number.isFinite(hour.tempC) ? formatTemp(hour.tempC, units) : '–',
      chance: chance >= 20 ? `${chance}%` : ''
    };
  }));
</script>

<ul class="weather-hours" aria-label={`Next ${items.length} hours`}>
  {#each items as item (item.key)}
    <li class="weather-hour">
      <span class="weather-hour-time">{item.time}</span>
      <WeatherGlyph name={item.glyph} size={20} label={item.condition} />
      <b class="weather-hour-temp">{item.temp}</b>
      <span class="weather-hour-chance">{item.chance}</span>
    </li>
  {/each}
</ul>

<style>
  .weather-hours {
    border-top: 1px solid var(--js-stroke-soft);
    display: grid;
    gap: var(--js-space-1-5) var(--js-space-0-5);
    grid-template-columns: repeat(8, minmax(0, 1fr));
    list-style: none;
    margin: 0;
    padding: var(--js-space-2) 0 0;
  }

  .weather-hour {
    color: var(--js-fg-muted);
    display: grid;
    font: var(--js-type-caption);
    font-variant-numeric: tabular-nums;
    gap: var(--js-space-0-5);
    justify-items: center;
    min-width: 0;
    white-space: nowrap;
  }

  .weather-hour-temp {
    color: var(--js-fg-strong);
    font-weight: var(--js-weight-semibold);
  }

  .weather-hour-chance {
    color: var(--island-rain);
    min-height: var(--js-leading-caption, 16px);
  }

  @media (forced-colors: active) {
    .weather-hour-chance {
      color: CanvasText;
    }
  }
</style>
