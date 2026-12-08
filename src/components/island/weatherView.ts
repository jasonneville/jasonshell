// View helpers for the island Weather tab: a defensive reader for the `weather_forecast` result and the small pieces of
// geometry and text the pane draws. Pure functions, no IPC; the domain rules (units, labels, headlines) live in
// src/features/island/weatherModel.ts.
import { conditionFromCode, conditionLabel, formatLocalTime, formatTemp, type Units } from '../../features/island/weatherModel';

export interface ForecastCurrent {
  tempC: number;
  feelsC: number;
  humidity: number;
  weatherCode: number;
  isDay: boolean;
  windKmh: number;
  windDirDeg: number;
  gustKmh: number;
  uv: number;
}
export interface ForecastHour {
  time: string; tempC: number; weatherCode: number; precipProb: number;
  feelsC: number; isDay: boolean; precipMm: number; windKmh: number; gustKmh: number; windDirDeg: number; uv: number;
  humidity: number | null; cloud: number | null; aqi: number | null;
}
export interface ForecastQuarter { time: string; precipMm: number }
export interface ForecastDay { date: string; weatherCode: number; minC: number; maxC: number; sunrise: string; sunset: string; precipProbMax: number | null }
export interface Forecast {
  fetchedAtMs: number;
  timezone: string;
  utcOffsetSeconds: number;
  current: ForecastCurrent;
  hourly: ForecastHour[];
  minutely: ForecastQuarter[];
  daily: ForecastDay[];
  aqi: number | null;
}

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value);
const num = (value: unknown) => (typeof value === 'number' ? value : Number.NaN);
const str = (value: unknown) => (typeof value === 'string' ? value : '');
/** A finite number or the fallback (never rejects a forecast over optional data). */
const numOr = (value: unknown, fallback: number) => (typeof value === 'number' && Number.isFinite(value) ? value : fallback);
const numOrNull = (value: unknown) => (typeof value === 'number' && Number.isFinite(value) ? value : null);

/** The forecast, or null when the shape is not one (a malformed answer is an error, never a crash). */
export function readForecast(value: unknown): Forecast | null {
  if (!isRecord(value) || !isRecord(value.current)) return null;
  if (!Array.isArray(value.hourly) || !Array.isArray(value.daily)) return null;
  const current = value.current;
  const tempC = num(current.tempC);
  if (!Number.isFinite(tempC)) return null;
  const daily = value.daily.filter(isRecord).map((day) => ({
    date: str(day.date), weatherCode: num(day.weatherCode), minC: num(day.minC), maxC: num(day.maxC), sunrise: str(day.sunrise), sunset: str(day.sunset), precipProbMax: numOrNull(day.precipProbMax)
  })).filter((day) => /^\d{4}-\d{2}-\d{2}/.test(day.date) && Number.isFinite(day.minC) && Number.isFinite(day.maxC));
  if (daily.length === 0) return null;
  const hourly = value.hourly.filter(isRecord).map((hour): ForecastHour => {
    const tempC = num(hour.tempC);
    const windKmh = numOr(hour.windKmh, 0);
    return {
      time: str(hour.time), tempC, weatherCode: num(hour.weatherCode), precipProb: num(hour.precipProb),
      feelsC: numOr(hour.feelsC, tempC),
      isDay: hour.isDay !== false,
      precipMm: numOr(hour.precipMm, 0),
      windKmh,
      gustKmh: numOr(hour.gustKmh, windKmh),
      windDirDeg: numOr(hour.windDirDeg, 0),
      uv: numOr(hour.uv, 0),
      humidity: numOrNull(hour.humidity),
      cloud: numOrNull(hour.cloud),
      aqi: numOrNull(hour.aqi)
    };
  }).filter((hour) => hour.time.length >= 16 && Number.isFinite(hour.tempC));
  const minutely = (Array.isArray(value.minutely) ? value.minutely : []).filter(isRecord).map((slot) => ({
    time: str(slot.time), precipMm: num(slot.precipMm)
  })).filter((slot) => slot.time.length >= 16 && Number.isFinite(slot.precipMm));
  const aqi = num(value.aqi);
  const fetchedAtMs = num(value.fetchedAtMs);
  const offset = num(value.utcOffsetSeconds);
  return {
    fetchedAtMs: Number.isFinite(fetchedAtMs) ? fetchedAtMs : Number.NaN,
    timezone: str(value.timezone),
    utcOffsetSeconds: Number.isFinite(offset) ? offset : 0,
    current: {
      tempC,
      feelsC: num(current.feelsC),
      humidity: num(current.humidity),
      weatherCode: num(current.weatherCode),
      isDay: current.isDay !== false,
      windKmh: num(current.windKmh),
      windDirDeg: num(current.windDirDeg),
      gustKmh: num(current.gustKmh),
      uv: num(current.uv)
    },
    hourly,
    minutely,
    daily,
    aqi: Number.isFinite(aqi) ? aqi : null
  };
}

/** The city's wall clock `nowMs` as a local ISO minute ('YYYY-MM-DDTHH:mm'), from the forecast's UTC offset. */
export const localIsoAt = (nowMs: number, offsetSeconds: number) => new Date(nowMs + offsetSeconds * 1000).toISOString().slice(0, 16);

/** "2:20 PM" in the user's own clock, for "showing data from ..." (built by hand: no locale-dependent spaces). */
export function userClock(ms: number): string {
  if (!Number.isFinite(ms)) return '';
  const date = new Date(ms);
  const hours = date.getHours();
  return `${hours % 12 || 12}:${String(date.getMinutes()).padStart(2, '0')} ${hours < 12 ? 'AM' : 'PM'}`;
}

/** "4PM" from a local ISO hour. */
export function hourLabel(iso: string): string {
  const hour = Number(iso.slice(11, 13));
  if (!Number.isInteger(hour)) return '';
  return `${hour % 12 || 12}${hour < 12 ? 'AM' : 'PM'}`;
}

const WEEKDAYS = ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'];
/** "Today" for the first row, then the short weekday of the local date. */
export function dayLabel(date: string, index: number): string {
  if (index === 0) return 'Today';
  const [year, month, day] = date.slice(0, 10).split('-').map(Number);
  const weekday = new Date(Date.UTC(year, month - 1, day)).getUTCDay();
  return WEEKDAYS[weekday] ?? '';
}

/** Percent offsets of a day's range inside the week's span (at least a sliver wide). */
export function rangeBar(min: number, max: number, weekMin: number, weekMax: number) {
  const span = Math.max(1, weekMax - weekMin);
  const left = ((min - weekMin) / span) * 100;
  const width = Math.max(4, ((max - min) / span) * 100);
  return { left: Math.max(0, Math.min(100 - width, left)), width: Math.min(100, width) };
}

export const percentIn = (value: number, weekMin: number, weekMax: number) =>
  Math.max(0, Math.min(100, ((value - weekMin) / Math.max(1, weekMax - weekMin)) * 100));

/** Bar scale (0..1) of a 15-minute precipitation amount: about 2 mm in a quarter fills the bar. */
export const precipScale = (mm: number) => (Number.isFinite(mm) && mm > 0 ? Math.min(1, Math.max(0.18, mm / 2)) : 0);

/** Glyph of a condition, with the night variants for clear and partly cloudy skies. */
export function glyphFor(condition: string, isDay: boolean): 'clear' | 'night' | 'partly' | 'partly-night' | 'cloudy' | 'fog' | 'drizzle' | 'rain' | 'snow' | 'storm' {
  if (condition === 'clear') return isDay ? 'clear' : 'night';
  if (condition === 'partly') return isDay ? 'partly' : 'partly-night';
  return condition === 'fog' || condition === 'drizzle' || condition === 'rain' || condition === 'snow' || condition === 'storm' ? condition : 'cloudy';
}

export type CityRowGlyph = ReturnType<typeof glyphFor>;
export interface CityRowInput {
  /** Full city label ("Seattle, Washington, United States"). */
  label: string;
  isDefault: boolean;
  isCurrent: boolean;
  forecast: Forecast | null;
  /** The last request failed; a row with data in hand still shows it. */
  failed: boolean;
  nowMs: number;
  units: Units;
  /** Today's low/high span across every loaded row: the shared scale of the range bars. */
  span: { min: number; max: number } | null;
}
export interface CityRowView {
  status: 'ready' | 'loading' | 'error';
  glyph: CityRowGlyph | null;
  sub: string;
  temp: string;
  low: string;
  high: string;
  bar: { left: number; width: number } | null;
  now: number | null;
  /** Accessible name of the row button. */
  label: string;
}

/** One row of the saved-city picker: placeholders while loading, "Unavailable" on failure, never NaN or undefined. */
export function cityRowView(input: CityRowInput): CityRowView {
  const { label, isDefault, isCurrent, forecast, failed, nowMs, units, span } = input;
  const join = (parts: string[]) => parts.filter(Boolean).join(', ');
  const named = [label, isDefault ? 'default city' : ''];
  const tail = isCurrent ? 'showing now' : '';
  if (!forecast) {
    return {
      status: failed ? 'error' : 'loading', glyph: null, sub: failed ? 'Unavailable' : 'Loading',
      temp: '–', low: '–', high: '–', bar: null, now: null,
      label: join([...named, failed ? 'forecast unavailable' : 'loading forecast', tail])
    };
  }
  const t = (celsius: number) => (Number.isFinite(celsius) ? formatTemp(celsius, units) : '–');
  const { current } = forecast;
  const today = forecast.daily[0];
  const condition = conditionFromCode(current.weatherCode);
  const conditionText = conditionLabel(condition, current.isDay);
  const localTime = formatLocalTime(localIsoAt(nowMs, forecast.utcOffsetSeconds));
  const temp = t(current.tempC);
  const low = t(today.minC);
  const high = t(today.maxC);
  // No bar (and no now-dot) without a finite day range and scale: NaN never reaches a style.
  const ranged = !!span && Number.isFinite(span.min) && Number.isFinite(span.max) && Number.isFinite(today.minC) && Number.isFinite(today.maxC);
  return {
    status: 'ready',
    glyph: glyphFor(condition, current.isDay),
    sub: [localTime, conditionText].filter(Boolean).join(' · '),
    temp,
    low,
    high,
    bar: ranged && span ? rangeBar(today.minC, today.maxC, span.min, span.max) : null,
    now: ranged && span && Number.isFinite(current.tempC) ? percentIn(current.tempC, span.min, span.max) : null,
    label: join([...named, temp, conditionText, `high ${high}`, `low ${low}`, localTime ? `local time ${localTime}` : '', tail])
  };
}

/** Today's low/high span across the forecasts in hand (null before any has arrived). */
export function todaySpan(forecasts: readonly (Forecast | null)[]): { min: number; max: number } | null {
  const days = forecasts.map((forecast) => forecast?.daily[0])
    .filter((day): day is ForecastDay => !!day && Number.isFinite(day.minC) && Number.isFinite(day.maxC));
  if (days.length === 0) return null;
  return { min: Math.min(...days.map((day) => day.minC)), max: Math.max(...days.map((day) => day.maxC)) };
}

/** Items whose label contains the trimmed query, case-insensitively; all of them for a blank query. */
export function filterByLabel<T>(items: readonly T[], query: string, labelOf: (item: T) => string): T[] {
  const needle = query.trim().toLowerCase();
  return needle ? items.filter((item) => labelOf(item).toLowerCase().includes(needle)) : [...items];
}

/** The IPC error's WeatherError kind (`details.kind`), defaulting to a bad response. */
export function errorKind(error: unknown): 'offline' | 'timeout' | 'badResponse' | 'invalidInput' | 'shuttingDown' {
  const kind = isRecord(error) && isRecord(error.details) ? error.details.kind : undefined;
  return kind === 'offline' || kind === 'timeout' || kind === 'invalidInput' || kind === 'shuttingDown' ? kind : 'badResponse';
}
