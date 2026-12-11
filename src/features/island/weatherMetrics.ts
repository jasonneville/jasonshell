/**
 * Graph metrics of the island Weather tab: the carousel catalogue and, per metric, the hourly series, the y domain, the
 * readout of one hour and the one-line summary. Pure: no DOM, no IPC, no clock. Every string is free of NaN / undefined.
 */
import {
  aqiLabel,
  compassPoint,
  conditionFromCode,
  conditionLabel,
  formatTemp,
  uvLabel,
  type Units
} from './weatherModel.js';

/** The fields of one forecast hour the metrics read (the reader's ForecastHour). */
export interface MetricHour {
  time: string;
  tempC: number;
  weatherCode: number;
  precipProb: number;
  feelsC: number;
  isDay: boolean;
  precipMm: number;
  windKmh: number;
  gustKmh: number;
  windDirDeg: number;
  uv: number;
  humidity: number | null;
  cloud: number | null;
  aqi: number | null;
}

export const METRIC_IDS = ['temp', 'precip', 'wind', 'uv', 'hum', 'aqi', 'cloud'] as const;
export type MetricId = (typeof METRIC_IDS)[number];
export type MetricKind = 'line' | 'bars' | 'wind' | 'area';

export interface MetricInfo {
  id: MetricId;
  label: string;
  short: string;
  kind: MetricKind;
  thresholds: [number, string][];
}

const INFO: Record<MetricId, Omit<MetricInfo, 'id'>> = {
  temp: { label: 'Temperature', short: 'Temp', kind: 'line', thresholds: [] },
  precip: { label: 'Precipitation', short: 'Precip', kind: 'bars', thresholds: [] },
  wind: { label: 'Wind', short: 'Wind', kind: 'wind', thresholds: [] },
  uv: { label: 'UV index', short: 'UV', kind: 'bars', thresholds: [[3, 'Moderate'], [6, 'High'], [8, 'Very high']] },
  hum: { label: 'Humidity', short: 'Humidity', kind: 'line', thresholds: [] },
  aqi: { label: 'Air quality', short: 'AQI', kind: 'bars', thresholds: [[50, 'Moderate'], [100, 'Unhealthy (sens.)']] },
  cloud: { label: 'Cloud cover', short: 'Cloud', kind: 'area', thresholds: [] }
};

export function isMetricId(value: unknown): value is MetricId {
  return typeof value === 'string' && (METRIC_IDS as readonly string[]).includes(value);
}

export function metricInfo(id: MetricId): MetricInfo {
  const info = INFO[id] ?? INFO.temp;
  return { id: INFO[id] ? id : 'temp', ...info, thresholds: info.thresholds.map(([at, name]) => [at, name] as [number, string]) };
}

/** The carousel metrics for these hours: air quality only when at least one hour has a reading. */
export function availableMetrics(hours: readonly MetricHour[]): MetricId[] {
  const hasAqi = hours.some((hour) => finite(hour?.aqi));
  return METRIC_IDS.filter((id) => id !== 'aqi' || hasAqi);
}

const finite = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value);
const orNull = (value: unknown): number | null => (finite(value) ? value : null);
const toTemp = (c: number, units: Units) => (units === 'imperial' ? (c * 9) / 5 + 32 : c);
const toSpeed = (kmh: number, units: Units) => (units === 'imperial' ? kmh * 0.621371 : kmh);
const speedUnit = (units: Units) => (units === 'imperial' ? 'mph' : 'km/h');

/** The y axis unit label of the metric's graph, e.g. `°C`, `km/h`, `%`, `UV`, `AQI`. */
export function metricUnit(id: MetricId, units: Units): string {
  switch (id) {
    case 'temp': return units === 'imperial' ? '°F' : '°C';
    case 'wind': return speedUnit(units);
    case 'uv': return 'UV';
    case 'aqi': return 'AQI';
    default: return '%';
  }
}

/** One number per hour, null where there is no reading (drawn as a gap). */
export function metricSeries(id: MetricId, hours: readonly MetricHour[], units: Units): (number | null)[] {
  return hours.map((hour) => {
    switch (id) {
      case 'temp': return finite(hour.tempC) ? toTemp(hour.tempC, units) : null;
      case 'precip': return orNull(hour.precipProb);
      case 'wind': return finite(hour.windKmh) ? toSpeed(hour.windKmh, units) : null;
      case 'uv': return orNull(hour.uv);
      case 'hum': return orNull(hour.humidity);
      case 'aqi': return orNull(hour.aqi);
      case 'cloud': return orNull(hour.cloud);
      default: return null;
    }
  });
}

/** Gust speed per hour in the display unit (the upper edge of the wind band); falls back to the wind speed. */
export function windGustSeries(hours: readonly MetricHour[], units: Units): (number | null)[] {
  return hours.map((hour) => {
    const gust = finite(hour.gustKmh) ? hour.gustKmh : hour.windKmh;
    return finite(gust) ? toSpeed(Math.max(gust, finite(hour.windKmh) ? hour.windKmh : 0), units) : null;
  });
}

const present = (values: readonly (number | null)[]) => values.filter(finite);
const maxOf = (values: readonly number[], fallback: number) => (values.length > 0 ? Math.max(...values) : fallback);
const minOf = (values: readonly number[], fallback: number) => (values.length > 0 ? Math.min(...values) : fallback);

/** The y axis range for the metric (always finite with max > min). */
export function metricDomain(id: MetricId, hours: readonly MetricHour[], units: Units): [number, number] {
  switch (id) {
    case 'temp': {
      const values = present(metricSeries('temp', hours, units));
      if (values.length === 0) return units === 'imperial' ? [30, 80] : [0, 25];
      return [Math.floor(minOf(values, 0) - 1), Math.ceil(maxOf(values, 0) + 1)];
    }
    case 'wind': {
      const gusts = present(hours.map((hour) => (finite(hour.gustKmh) ? toSpeed(hour.gustKmh, units) : null)));
      const winds = present(metricSeries('wind', hours, units));
      return [0, Math.ceil(Math.max(maxOf(gusts, 0), maxOf(winds, 0)) + 4)];
    }
    case 'uv': return [0, Math.max(11, Math.ceil(maxOf(present(metricSeries('uv', hours, units)), 0)))];
    case 'aqi': return [0, Math.max(100, maxOf(present(metricSeries('aqi', hours, units)), 0) + 10)];
    default: return [0, 100];
  }
}

const UNAVAILABLE: Record<MetricId, string> = {
  temp: 'Temperature unavailable',
  precip: 'Precipitation unavailable',
  wind: 'Wind unavailable',
  uv: 'UV unavailable',
  hum: 'Humidity unavailable',
  aqi: 'Air quality unavailable',
  cloud: 'Cloud cover unavailable'
};

/** Precipitation amount: an hour reads 0.1 mm / 0.01 in, a total reads 1 mm / 0.1 in. */
function amount(mm: number, units: Units, hourly: boolean): string {
  const safe = finite(mm) ? Math.max(0, mm) : 0;
  if (units === 'imperial') return `${(safe / 25.4).toFixed(hourly ? 2 : 1)} in`;
  return `${hourly ? safe.toFixed(1) : Math.round(safe)} mm`;
}

/** The readout of hour i, e.g. `20° · Feels 18° · Rain`. */
export function metricRead(id: MetricId, hours: readonly MetricHour[], i: number, units: Units): string {
  const hour = Number.isInteger(i) && i >= 0 && i < hours.length ? hours[i] : undefined;
  if (!hour) return UNAVAILABLE[id] ?? 'Unavailable';
  switch (id) {
    case 'temp':
      if (!finite(hour.tempC)) return UNAVAILABLE.temp;
      return `${formatTemp(hour.tempC, units)} · Feels ${formatTemp(finite(hour.feelsC) ? hour.feelsC : hour.tempC, units)} · ${conditionLabel(conditionFromCode(hour.weatherCode), hour.isDay !== false)}`;
    case 'precip': {
      if (!finite(hour.precipProb)) return UNAVAILABLE.precip;
      return `${Math.round(hour.precipProb)}% chance · ${amount(hour.precipMm, units, true)}`;
    }
    case 'wind': {
      if (!finite(hour.windKmh)) return UNAVAILABLE.wind;
      const gust = finite(hour.gustKmh) ? hour.gustKmh : hour.windKmh;
      const from = compassPoint(hour.windDirDeg);
      return `${Math.round(toSpeed(hour.windKmh, units))} ${speedUnit(units)} · gusts ${Math.round(toSpeed(gust, units))}${from ? ` · from ${from}` : ''}`;
    }
    case 'uv':
      if (!finite(hour.uv)) return UNAVAILABLE.uv;
      return `UV ${Math.round(hour.uv)} · ${uvLabel(hour.uv)}`;
    case 'hum':
      return finite(hour.humidity) ? `${Math.round(hour.humidity)}% relative humidity` : UNAVAILABLE.hum;
    case 'aqi':
      return finite(hour.aqi) ? `US AQI ${Math.round(hour.aqi)} · ${aqiLabel(hour.aqi)}` : UNAVAILABLE.aqi;
    case 'cloud':
      return finite(hour.cloud) ? `${Math.round(hour.cloud)}% cloud cover` : UNAVAILABLE.cloud;
    default:
      return 'Unavailable';
  }
}

const range = (values: number[], noun: string, empty: string) =>
  values.length === 0 ? empty : `${noun} ${Math.round(minOf(values, 0))} to ${Math.round(maxOf(values, 0))}%`;

/** One line for "Next 24 h: ..." and the graph's accessible name. */
export function metricSummary(id: MetricId, hours: readonly MetricHour[], units: Units): string {
  switch (id) {
    case 'temp': {
      const temps = present(hours.map((hour) => orNull(hour.tempC)));
      if (temps.length === 0) return 'no temperature readings';
      const now = finite(hours[0]?.tempC) ? hours[0].tempC : temps[0];
      return `from ${formatTemp(now, units)} now, high ${formatTemp(maxOf(temps, 0), units)}, low ${formatTemp(minOf(temps, 0), units)}`;
    }
    case 'precip': {
      const chances = present(metricSeries('precip', hours, units));
      if (chances.length === 0) return 'no precipitation readings';
      const total = hours.reduce((sum, hour) => sum + (finite(hour.precipMm) ? Math.max(0, hour.precipMm) : 0), 0);
      return `chance peaks ${Math.round(maxOf(chances, 0))}%, about ${amount(total, units, false)} in total`;
    }
    case 'wind': {
      const winds = present(hours.map((hour) => orNull(hour.windKmh)));
      if (winds.length === 0) return 'no wind readings';
      const gusts = present(hours.map((hour) => orNull(hour.gustKmh)));
      const topWind = Math.round(toSpeed(maxOf(winds, 0), units));
      const topGust = Math.round(toSpeed(Math.max(maxOf(gusts, 0), maxOf(winds, 0)), units));
      return `wind up to ${topWind} ${speedUnit(units)}, gusts to ${topGust}`;
    }
    case 'uv': {
      const uvs = present(metricSeries('uv', hours, units));
      if (uvs.length === 0) return 'no UV readings';
      const peak = maxOf(uvs, 0);
      return `UV peaks ${Math.round(peak)}, ${uvLabel(peak)}`;
    }
    case 'hum': return range(present(metricSeries('hum', hours, units)), 'humidity', 'no humidity readings');
    case 'aqi': {
      const aqis = present(metricSeries('aqi', hours, units));
      return aqis.length === 0 ? 'no air quality readings' : `US AQI up to ${Math.round(maxOf(aqis, 0))}`;
    }
    case 'cloud': return range(present(metricSeries('cloud', hours, units)), 'cloud', 'no cloud cover readings');
    default: return '';
  }
}
