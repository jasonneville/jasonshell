/**
 * Pure model of the island Weather tab: WMO code mapping, unit conversion, labels, headlines and the defensive
 * parse of the saved state. No DOM, no IPC, no clock reads: callers pass the time in. Every formatter tolerates
 * bad input and returns text without `NaN` or `undefined`.
 */
import type { WeatherCity, WeatherState } from '../../ipc/bindings.js';

export type { WeatherCity, WeatherState };

export type WeatherCondition = 'clear' | 'partly' | 'cloudy' | 'fog' | 'drizzle' | 'rain' | 'snow' | 'storm';
export type Units = 'metric' | 'imperial';
export type UnitsPreference = 'auto' | Units;

export const MAX_CITIES = 10;

const DASH = '—';
const MINUS = '−';

const inRange = (code: number, from: number, to: number) => code >= from && code <= to;

/** WMO weather code to one of eight conditions; anything unknown is `cloudy`. */
export function conditionFromCode(code: unknown): WeatherCondition {
  if (typeof code !== 'number' || !Number.isInteger(code)) return 'cloudy';
  if (code === 0) return 'clear';
  if (code === 1 || code === 2) return 'partly';
  if (code === 45 || code === 48) return 'fog';
  if (inRange(code, 51, 57)) return 'drizzle';
  if (inRange(code, 61, 67) || inRange(code, 80, 82)) return 'rain';
  if (inRange(code, 71, 77) || code === 85 || code === 86) return 'snow';
  if (inRange(code, 95, 99)) return 'storm';
  return 'cloudy';
}

export function conditionLabel(condition: WeatherCondition, isDay = true): string {
  switch (condition) {
    case 'clear': return isDay ? 'Sunny' : 'Clear';
    case 'partly': return 'Partly cloudy';
    case 'fog': return 'Fog';
    case 'drizzle': return 'Drizzle';
    case 'rain': return 'Rain';
    case 'snow': return 'Snow';
    case 'storm': return 'Thunderstorm';
    default: return 'Cloudy';
  }
}

const IMPERIAL_REGIONS = new Set(['US', 'LR', 'MM']);

/** Explicit preferences win; `auto` is imperial for the US, Liberia and Myanmar locales, metric elsewhere. */
export function resolveUnits(pref: UnitsPreference, locale: string): Units {
  if (pref === 'metric' || pref === 'imperial') return pref;
  try {
    const region = new Intl.Locale(locale).region;
    return region !== undefined && IMPERIAL_REGIONS.has(region) ? 'imperial' : 'metric';
  } catch {
    return 'metric';
  }
}

/** Whole degrees in the chosen unit, never negative zero. */
export function tempValue(c: number, u: Units): number {
  const rounded = Math.round(u === 'imperial' ? (c * 9) / 5 + 32 : c);
  return rounded === 0 ? 0 : rounded;
}

export function formatTemp(c: number, u: Units): string {
  const value = tempValue(c, u);
  if (!Number.isFinite(value)) return `${DASH}°`;
  return `${value < 0 ? MINUS : ''}${Math.abs(value)}°`;
}

export function formatWind(kmh: number, u: Units): string {
  const value = Math.round(u === 'imperial' ? kmh * 0.621371 : kmh);
  if (!Number.isFinite(value)) return DASH;
  return `${value} ${u === 'imperial' ? 'mph' : 'km/h'}`;
}

const POINTS = ['N', 'NE', 'E', 'SE', 'S', 'SW', 'W', 'NW'] as const;

/** Eight-point compass direction for a bearing in degrees (wraps, accepts negatives). */
export function compassPoint(deg: number): string {
  if (!Number.isFinite(deg)) return '';
  const wrapped = ((deg % 360) + 360) % 360;
  return POINTS[Math.floor(wrapped / 45 + 0.5) % 8];
}

export function uvLabel(uv: number): string {
  if (!Number.isFinite(uv)) return '';
  if (uv < 3) return 'Low';
  if (uv < 6) return 'Moderate';
  if (uv < 8) return 'High';
  if (uv < 11) return 'Very high';
  return 'Extreme';
}

/** Dew point in °C from the air temperature and relative humidity (Magnus formula); null for unusable input. */
export function dewPointC(tempC: number, humidity: number): number | null {
  if (!Number.isFinite(tempC) || !Number.isFinite(humidity) || humidity <= 0 || humidity > 100) return null;
  const gamma = Math.log(humidity / 100) + (17.62 * tempC) / (243.12 + tempC);
  const dew = (243.12 * gamma) / (17.62 - gamma);
  return Number.isFinite(dew) ? dew : null;
}

/** Feels-like relative to the air, in whole display degrees: "Wind chill" when colder, "Warmer" when warmer. */
export function feelsLabel(tempC: number, feelsC: number, u: Units): string {
  if (!Number.isFinite(tempC) || !Number.isFinite(feelsC)) return '';
  const difference = tempValue(feelsC, u) - tempValue(tempC, u);
  if (difference < 0) return 'Wind chill';
  return difference > 0 ? 'Warmer' : 'Same as air';
}

/** US AQI level key for the coloured dot (always shown next to its category text). */
export function aqiLevel(aqi: number): 'good' | 'moderate' | 'sensitive' | 'unhealthy' {
  if (!Number.isFinite(aqi) || aqi <= 50) return 'good';
  if (aqi <= 100) return 'moderate';
  return aqi <= 150 ? 'sensitive' : 'unhealthy';
}

/** US AQI categories. */
export function aqiLabel(aqi: number): string {
  if (!Number.isFinite(aqi)) return '';
  if (aqi <= 50) return 'Good';
  if (aqi <= 100) return 'Moderate';
  if (aqi <= 150) return 'Unhealthy for some';
  if (aqi <= 200) return 'Unhealthy';
  if (aqi <= 300) return 'Very unhealthy';
  return 'Hazardous';
}

// ------------------------------------------------------------------------------------------------ local time

const LOCAL_ISO = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2})/;

/** Minutes since an arbitrary epoch for a local ISO string, or `null`. No timezone math: the clock is read as written. */
function localMinutes(iso: unknown): number | null {
  if (typeof iso !== 'string') return null;
  const match = LOCAL_ISO.exec(iso);
  if (!match) return null;
  const [year, month, day, hour, minute] = match.slice(1).map(Number);
  if (hour > 23 || minute > 59 || month < 1 || month > 12 || day < 1 || day > 31) return null;
  return Date.UTC(year, month - 1, day, hour, minute) / 60_000;
}

/** `3:05 PM` from a local ISO string; empty for anything unreadable. */
export function formatLocalTime(iso: unknown): string {
  const match = typeof iso === 'string' ? LOCAL_ISO.exec(iso) : null;
  if (!match || localMinutes(iso) === null) return '';
  const hour = Number(match[4]);
  return `${hour % 12 || 12}:${match[5]} ${hour < 12 ? 'AM' : 'PM'}`;
}

/** A 15-minute slot is wet for any measurable precipitation: finite and above zero (drizzle is often under 0.1 mm). */
export function isWetMm(mm: unknown): boolean {
  return typeof mm === 'number' && Number.isFinite(mm) && mm > 0;
}

export type PrecipKind = 'drizzle' | 'rain' | 'snow' | 'sleet';

/** Headline from the next hour of 15-minute precipitation, worded for the kind of precipitation (default rain). */
export function precipHeadline(
  minutely: readonly { time: string; precipMm: number }[] | null | undefined,
  nowIso: string,
  kind: PrecipKind | null = null
): string {
  const now = localMinutes(nowIso);
  if (!Array.isArray(minutely) || now === null) return '';
  const word = kind ?? 'rain';
  const noun = word.charAt(0).toUpperCase() + word.slice(1);
  const slots = minutely
    .map((slot) => ({ at: localMinutes(slot?.time), mm: slot?.precipMm }))
    .filter((slot): slot is { at: number; mm: number } => slot.at !== null)
    .sort((a, b) => a.at - b.at);
  if (slots.length === 0) return '';
  // The slot that covers now (the latest one that started), then everything that starts inside the next hour.
  const started = slots.filter((slot) => slot.at <= now);
  const first = started.length > 0 ? slots.indexOf(started[started.length - 1]) : 0;
  const window = slots.slice(first).filter((slot, index) => index === 0 || slot.at < now + 60);
  const wet = (slot: { mm: number }) => isWetMm(slot.mm);
  const raining = wet(window[0]);
  const change = window.find((slot) => wet(slot) !== raining);
  if (!change) return raining ? `${noun} continuing for the next hour` : `No ${word} expected in the next hour`;
  const minutes = Math.max(1, Math.round(change.at - now));
  return raining ? `${noun} stops in ~${minutes} min` : `${noun} starting in ~${minutes} min`;
}

export interface SunTile {
  label: 'Sunset' | 'Sunrise';
  time: string;
  detail: string;
}

/** The sun tile: a countdown to sunset by day, otherwise the next sunrise with today's sunset as the detail. */
export function sunTile(nowLocalIso: string, sunriseIso: string, sunsetIso: string): SunTile {
  const now = localMinutes(nowLocalIso);
  const rise = localMinutes(sunriseIso);
  const set = localMinutes(sunsetIso);
  const riseText = formatLocalTime(sunriseIso) || DASH;
  const setText = formatLocalTime(sunsetIso);
  const isDay = now !== null && rise !== null && set !== null && now > rise && now < set;
  if (isDay) {
    const left = Math.max(0, Math.round(set - now));
    const hours = Math.floor(left / 60);
    const minutes = left % 60;
    const detail = hours === 0 ? `in ${minutes} m` : minutes === 0 ? `in ${hours} h` : `in ${hours} h ${minutes} m`;
    return { label: 'Sunset', time: setText, detail };
  }
  if (rise === null && set !== null && now !== null && now < set) {
    return { label: 'Sunset', time: setText, detail: '' };
  }
  return { label: 'Sunrise', time: riseText, detail: setText ? `Sunset ${setText}` : '' };
}

/** `Updated just now`, `Updated 3 min ago`, `Updated 2 h ago`; a clock that ran backwards reads as just now. */
export function formatUpdated(fetchedAtMs: number, nowMs: number): string {
  const elapsed = nowMs - fetchedAtMs;
  if (!Number.isFinite(elapsed)) return 'Updated recently';
  if (elapsed < 60_000) return 'Updated just now';
  if (elapsed < 3_600_000) return `Updated ${Math.floor(elapsed / 60_000)} min ago`;
  return `Updated ${Math.floor(elapsed / 3_600_000)} h ago`;
}

// ------------------------------------------------------------------------------------------------ saved state

export const DEFAULT_WEATHER_STATE: WeatherState = {
  version: 1,
  cities: [],
  defaultCityId: null,
  activeCityId: null,
  units: 'auto',
  lastTab: 'media'
};

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

const finiteWithin = (value: unknown, limit: number): value is number =>
  typeof value === 'number' && Number.isFinite(value) && Math.abs(value) <= limit;

function parseCity(value: unknown): WeatherCity | null {
  if (!isObject(value)) return null;
  const { id, name, admin1, country, countryCode, latitude, longitude, timezone } = value;
  if (typeof id !== 'string' || id === '' || typeof name !== 'string' || name.trim() === '') return null;
  if (!finiteWithin(latitude, 90) || !finiteWithin(longitude, 180)) return null;
  return {
    id,
    name,
    admin1: typeof admin1 === 'string' ? admin1 : null,
    country: typeof country === 'string' ? country : '',
    countryCode: typeof countryCode === 'string' ? countryCode : '',
    latitude,
    longitude,
    timezone: typeof timezone === 'string' ? timezone : ''
  };
}

/** A usable state from anything: bad pieces are dropped or repaired, garbage gives the default. Never mutates its input. */
export function parseWeatherState(value: unknown): WeatherState {
  const fresh = (): WeatherState => ({ ...DEFAULT_WEATHER_STATE, cities: [] });
  if (!isObject(value) || value.version !== 1) return fresh();
  const cities: WeatherCity[] = [];
  const seen = new Set<string>();
  for (const entry of Array.isArray(value.cities) ? value.cities : []) {
    if (cities.length >= MAX_CITIES) break;
    const city = parseCity(entry);
    if (city && !seen.has(city.id)) {
      seen.add(city.id);
      cities.push(city);
    }
  }
  const known = (id: unknown): string | null => (typeof id === 'string' && seen.has(id) ? id : null);
  const state: WeatherState = {
    version: 1,
    cities,
    defaultCityId: known(value.defaultCityId),
    activeCityId: known(value.activeCityId),
    units: value.units === 'metric' || value.units === 'imperial' ? value.units : 'auto',
    lastTab: (value.lastTab === 'weather' || value.lastTab === 'news' ? value.lastTab : 'media') as WeatherState['lastTab']
  };
  const split = parseRadarSplit(value.radarSplit);
  // Absent (never null) when unset, so a legacy state and a never-resized state are the same value on the wire.
  return split === null ? state : { ...state, radarSplit: split };
}

/** The saved radar/graph split: the graph's share of the room, strictly between 0 and 1; anything else is "not set". */
export function parseRadarSplit(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) && value > 0 && value < 1 ? value : null;
}

/** The state with the split set (or cleared with `null`); the key is dropped, not nulled, when cleared. */
export function withRadarSplit(state: WeatherState, share: number | null): WeatherState {
  const { radarSplit: _previous, ...rest } = state;
  const split = parseRadarSplit(share);
  return split === null ? rest : { ...rest, radarSplit: split };
}

/** `Seattle, Washington, United States`: name, region and country, blanks skipped. */
export function cityLabel(city: Pick<WeatherCity, 'name' | 'admin1' | 'country'>): string {
  return [city.name, city.admin1, city.country]
    .filter((part): part is string => typeof part === 'string' && part.trim() !== '')
    .map((part) => part.trim())
    .join(', ');
}
