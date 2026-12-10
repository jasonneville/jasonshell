// Weather wire fixtures shared by the component tests (vitest) and the island browser fixture. No test-runner imports.
// Shapes follow the Rust wire contract (camelCase): WeatherCity, WeatherForecast, WeatherState (`weather` UI-state section).

export interface WeatherCityWire {
  id: string; name: string; admin1: string | null; country: string; countryCode: string;
  latitude: number; longitude: number; timezone: string;
}

export const SEATTLE: WeatherCityWire = { id: 'om:5809844', name: 'Seattle', admin1: 'Washington', country: 'United States', countryCode: 'US', latitude: 47.6062, longitude: -122.3321, timezone: 'America/Los_Angeles' };
export const TOKYO: WeatherCityWire = { id: 'om:1850147', name: 'Tokyo', admin1: 'Tokyo', country: 'Japan', countryCode: 'JP', latitude: 35.6895, longitude: 139.6917, timezone: 'Asia/Tokyo' };
export const LONDON: WeatherCityWire = { id: 'om:2643743', name: 'London', admin1: 'England', country: 'United Kingdom', countryCode: 'GB', latitude: 51.5085, longitude: -0.1257, timezone: 'Europe/London' };
export const SPRINGFIELD_IL: WeatherCityWire = { id: 'om:4250542', name: 'Springfield', admin1: 'Illinois', country: 'United States', countryCode: 'US', latitude: 39.7990, longitude: -89.6440, timezone: 'America/Chicago' };
export const SPRINGFIELD_MO: WeatherCityWire = { id: 'om:4409896', name: 'Springfield', admin1: 'Missouri', country: 'United States', countryCode: 'US', latitude: 37.2090, longitude: -93.2923, timezone: 'America/Chicago' };
export const SPRINGFIELD_OR: WeatherCityWire = { id: 'om:5754427', name: 'Springfield', admin1: 'Oregon', country: 'United States', countryCode: 'US', latitude: 44.0462, longitude: -123.0220, timezone: 'America/Los_Angeles' };

/** City `n` of a numbered family (for the 10-city cap). */
export const numberedCity = (n: number): WeatherCityWire => ({
  id: `om:${9000 + n}`, name: `Town ${n}`, admin1: `Region ${n}`, country: 'Testland', countryCode: 'TL',
  latitude: 10 + n, longitude: 20 + n, timezone: 'UTC'
});

export interface WeatherStateWire {
  version: 1; cities: WeatherCityWire[]; defaultCityId: string | null; activeCityId: string | null;
  units: 'auto' | 'metric' | 'imperial'; lastTab: 'media' | 'weather' | 'news';
  /** The radar / graph split: the graph's share of the room they share (0 < x < 1); absent = default. */
  radarSplit?: number;
}
export const weatherState = (over: Partial<WeatherStateWire> = {}): WeatherStateWire => ({
  version: 1, cities: [], defaultCityId: null, activeCityId: null, units: 'metric', lastTab: 'media', ...over
});

/** Fixed system time the component tests pin: 2026-12-07 14:20 in Seattle (UTC-8), a Monday. */
export const NOW_MS = Date.UTC(2026, 11, 7, 22, 20, 0);
export const SEATTLE_OFFSET_SECONDS = -28800;

const pad = (n: number) => String(n).padStart(2, '0');
const localIso = (ms: number) => new Date(ms).toISOString().slice(0, 16);

export interface ForecastOptions {
  nowMs?: number;
  offsetSeconds?: number;
  timezone?: string;
  current?: Partial<{ tempC: number; feelsC: number; humidity: number; weatherCode: number; isDay: boolean; windKmh: number; windDirDeg: number; gustKmh: number; uv: number }>;
  /** 8 values, one per 15 minutes from the current quarter hour. Default: rain now, dry from +25 min ("Rain stops in ~25 min" at xx:20). */
  minutely?: number[];
  aqi?: number | null;
  /** Age of the data, to render "Updated N min ago". */
  ageMs?: number;
  /** Local sunrise / sunset clock times of every day. */
  sunrise?: string; sunset?: string;
}

/** A full `weather_forecast` result, local times derived from `nowMs + offsetSeconds`. */
export function forecastFor(options: ForecastOptions = {}) {
  const nowMs = options.nowMs ?? NOW_MS;
  const offsetSeconds = options.offsetSeconds ?? SEATTLE_OFFSET_SECONDS;
  const localNow = nowMs + offsetSeconds * 1000;
  const hourStart = Math.floor(localNow / 3_600_000) * 3_600_000;
  const quarterStart = Math.floor(localNow / 900_000) * 900_000;
  const dayStart = Math.floor(localNow / 86_400_000) * 86_400_000;
  const temps = [20, 21, 21, 20, 19, 18, 17, 16, 15, 14, 14, 13, 13, 12, 12, 12, 11, 11, 11, 10, 10, 10, 10, 10];
  const minutely = options.minutely ?? [0.8, 0.5, 0, 0, 0, 0, 0, 0];
  const sunrise = options.sunrise ?? '07:46';
  const sunset = options.sunset ?? '16:18';
  const week = [
    { weatherCode: 61, minC: 12, maxC: 22 }, { weatherCode: 3, minC: 9, maxC: 15 }, { weatherCode: 0, minC: 5, maxC: 19 },
    { weatherCode: 2, minC: 8, maxC: 17 }, { weatherCode: 63, minC: 10, maxC: 14 }, { weatherCode: 71, minC: -2, maxC: 3 },
    { weatherCode: 45, minC: 0, maxC: 5 }
  ];
  const precipProbMax = [90, 40, 0, 10, 80, 100, null];
  const localHour = (index: number) => new Date(hourStart + index * 3_600_000).getUTCHours();
  const aqiNow = options.aqi === undefined ? 41 : options.aqi;
  return {
    fetchedAtMs: nowMs - (options.ageMs ?? 0),
    timezone: options.timezone ?? 'America/Los_Angeles',
    utcOffsetSeconds: offsetSeconds,
    current: { tempC: 20, feelsC: 18, humidity: 55, weatherCode: 61, isDay: true, windKmh: 14, windDirDeg: 225, gustKmh: 24, uv: 4, ...options.current },
    hourly: temps.map((tempC, index) => ({
      time: `${localIso(hourStart + index * 3_600_000)}`, tempC, weatherCode: index < 3 ? 61 : 3, precipProb: index < 3 ? 70 : 10,
      feelsC: tempC - 2,
      isDay: localHour(index) >= 8 && localHour(index) < 17,
      // Hour 1 is the wet hour; the rest are dry.
      precipMm: index === 1 ? 2.4 : index === 0 ? 0.8 : 0,
      windKmh: 14 + (index % 6),
      gustKmh: 24 + (index % 6),
      windDirDeg: (225 + index * 10) % 360,
      uv: Math.max(0, 4 - Math.abs(index - 2)),
      // Hour 5 has no humidity reading (null on the wire).
      humidity: index === 5 ? null : 55 + (index % 10),
      cloud: index === 5 ? null : (index * 4) % 101,
      aqi: aqiNow === null ? null : aqiNow + index
    })),
    minutely: minutely.map((precipMm, index) => ({ time: localIso(quarterStart + index * 900_000), precipMm })),
    daily: week.map((day, index) => {
      const date = new Date(dayStart + index * 86_400_000).toISOString().slice(0, 10);
      return { date, ...day, precipProbMax: precipProbMax[index], sunrise: `${date}T${sunrise}`, sunset: `${date}T${sunset}` };
    }),
    aqi: aqiNow
  };
}

export type ForecastWire = ReturnType<typeof forecastFor>;

/** The IPC error a failed fetch rejects with (IpcError code + details.kind carry the WeatherError kind). */
export const weatherFailure = (kind: 'offline' | 'timeout' | 'badResponse' | 'invalidInput' | 'shuttingDown') => ({
  code: kind === 'timeout' ? 'timeout' : kind === 'invalidInput' ? 'invalid' : kind === 'shuttingDown' ? 'cancelled' : 'unavailable',
  message: kind === 'offline' ? 'Weather is offline' : `Weather request failed (${kind})`,
  details: { kind }
});

/** Rough request time check helper for tests: `HH:MM` text of a local ISO. */
export const clock = (iso: string) => `${pad(Number(iso.slice(11, 13)))}:${iso.slice(14, 16)}`;

/** Default geocoder used by the harnesses: matches by case-insensitive prefix, same ordering as the table. */
export const GEOCODER_TABLE: WeatherCityWire[] = [SEATTLE, TOKYO, LONDON, SPRINGFIELD_IL, SPRINGFIELD_MO, SPRINGFIELD_OR];
export const geocode = (query: string): WeatherCityWire[] => {
  const needle = query.trim().toLowerCase();
  return needle.length < 2 ? [] : GEOCODER_TABLE.filter((city) => city.name.toLowerCase().startsWith(needle));
};
