// Weather state of one island panel window. Rust owns the saved cities, units and the remembered tab (the `weather`
// UI-state section, read from the `ui-state` feed the panel already follows) and every network call (the
// `weather_forecast` command). This class keeps only what a panel needs between paints: the parsed section, an
// optimistic copy of a save in flight, and a per-city forecast cache in memory (never persisted). Writes go through
// `save_weather_state` one at a time (the panel has no generic UI-state writer).
import { createSubscriber } from 'svelte/reactivity';
import { IPC_COMMANDS } from '../../ipc/commands';
import { invoke } from '../../ipc/invoke';
import { uiState } from '../../lib/uiState';
import { DEFAULT_WEATHER_STATE, parseWeatherState, type WeatherState } from '../../features/island/weatherModel';
import { errorKind, readForecast, type Forecast } from './weatherView';

export type WeatherCity = WeatherState['cities'][number];
export type WeatherFailure = ReturnType<typeof errorKind>;

export interface ForecastEntry {
  forecast: Forecast | null;
  /** Date.now() of the forecast in hand (the 10 minute freshness rule reads this). */
  receivedAt: number;
  loading: boolean;
  error: WeatherFailure | null;
}

/** Data younger than this is reused on open and on a revisit. */
export const FRESH_MS = 10 * 60_000;
/** While open on the Weather tab the active city refreshes this often. */
export const REFRESH_MS = 15 * 60_000;

const CITY_KEYS = ['id', 'name', 'admin1', 'country', 'countryCode', 'latitude', 'longitude', 'timezone'] as const;

/** Exactly the wire fields of a city (a search result may carry more). */
export function wireCity(city: WeatherCity): WeatherCity {
  return Object.fromEntries(CITY_KEYS.map((key) => [key, city[key as keyof WeatherCity] ?? null])) as unknown as WeatherCity;
}

type Section = { revision: number; value: unknown } | null;

export class WeatherController {
  readonly #subscribe = createSubscriber((update) => uiState().subscribe(() => update()));
  #optimistic = $state.raw<{ value: WeatherState; revision: number | null } | null>(null);
  #entries = $state.raw<Record<string, ForecastEntry>>({});
  #requests = new Map<string, number>();
  #nextRequest = 0;
  #lastRevision = 0;
  #queue: Promise<unknown> = Promise.resolve();
  /** Wall clock of the last paint tick (local times, "Updated N min ago"). */
  now = $state(Date.now());

  #section(): Section {
    this.#subscribe();
    const section = uiState().section('weather' as never) as Section;
    return section && typeof section.revision === 'number' ? section : null;
  }

  /** The saved state: the save in flight until the feed carries it, else what Rust holds. */
  readonly state = $derived.by((): WeatherState => {
    const section = this.#section();
    const optimistic = this.#optimistic;
    if (optimistic && (optimistic.revision === null || (section?.revision ?? 0) < optimistic.revision)) return optimistic.value;
    return section && section.value !== null && section.value !== undefined ? parseWeatherState(section.value) : DEFAULT_WEATHER_STATE;
  });

  /**
   * True once Rust's first ui-state snapshot has arrived, whether or not it carries a weather section. Before that
   * `state` is only the default, so nothing may be saved from it.
   */
  get loaded(): boolean {
    this.#subscribe();
    return uiState().snapshot !== null;
  }

  /** Resolves when the first snapshot is in hand (at once if it already is). */
  #whenLoaded(): Promise<void> {
    if (uiState().snapshot) return Promise.resolve();
    return new Promise((resolve) => {
      const stop = uiState().subscribe(() => {
        if (!uiState().snapshot) return;
        stop();
        resolve();
      });
    });
  }

  /** A city id is still worth caching: saved, or unknowable yet (before the first snapshot). */
  #isSaved(id: string): boolean {
    return !uiState().snapshot || this.state.cities.some((city) => city.id === id);
  }

  /** Drop cached forecasts and request markers of cities no longer saved. */
  #prune(cities: readonly WeatherCity[]) {
    const keep = new Set(cities.map((city) => city.id));
    for (const id of [...this.#requests.keys()]) if (!keep.has(id)) this.#requests.delete(id);
    if (Object.keys(this.#entries).every((id) => keep.has(id))) return;
    this.#entries = Object.fromEntries(Object.entries(this.#entries).filter(([id]) => keep.has(id)));
  }

  /** The shown city: the active one, else the default, else the first. */
  readonly activeCity = $derived.by((): WeatherCity | null => {
    const { cities, activeCityId, defaultCityId } = this.state;
    return cities.find((city) => city.id === activeCityId) ?? cities.find((city) => city.id === defaultCityId) ?? cities[0] ?? null;
  });

  readonly activeEntry = $derived(this.activeCity ? this.#entries[this.activeCity.id] ?? null : null);

  entry(id: string): ForecastEntry | null {
    return this.#entries[id] ?? null;
  }

  tick(): void {
    this.now = Date.now();
  }

  /** Fetch the city's forecast unless fresh data (or a request) is already there. `force` is Retry. */
  ensure(city: WeatherCity, force = false): void {
    const current = this.#entries[city.id];
    const now = Date.now();
    if (!force && current?.loading) return;
    if (!force && current?.forecast && !current.error && now - current.receivedAt < FRESH_MS) return;
    const request = ++this.#nextRequest;
    this.#requests.set(city.id, request);
    this.#put(city.id, { forecast: current?.forecast ?? null, receivedAt: current?.receivedAt ?? 0, loading: true, error: current?.error ?? null });
    invoke(IPC_COMMANDS.weatherForecast, { latitude: city.latitude, longitude: city.longitude })
      .then((value: unknown) => {
        if (this.#requests.get(city.id) !== request) return;
        this.#requests.delete(city.id);
        // The city was removed while its request ran: keep nothing for it.
        if (!this.#isSaved(city.id)) return this.#drop(city.id);
        const forecast = readForecast(value);
        if (!forecast) {
          console.error('Island panel: the weather forecast was malformed');
          this.#fail(city.id, 'badResponse');
          return;
        }
        const receivedAt = Date.now();
        const age = Number.isFinite(forecast.fetchedAtMs) && forecast.fetchedAtMs <= receivedAt ? forecast.fetchedAtMs : receivedAt;
        this.#put(city.id, { forecast, receivedAt: age, loading: false, error: null });
      })
      .catch((error: unknown) => {
        if (this.#requests.get(city.id) !== request) return;
        this.#requests.delete(city.id);
        if (!this.#isSaved(city.id)) return this.#drop(city.id);
        this.#fail(city.id, errorKind(error));
      });
  }

  #fail(id: string, error: WeatherFailure) {
    const current = this.#entries[id];
    this.#put(id, { forecast: current?.forecast ?? null, receivedAt: current?.receivedAt ?? 0, loading: false, error });
  }

  #drop(id: string) {
    if (!(id in this.#entries)) return;
    const { [id]: _removed, ...rest } = this.#entries;
    this.#entries = rest;
  }

  #put(id: string, entry: ForecastEntry) {
    this.#entries = { ...this.#entries, [id]: entry };
  }

  /**
   * One save at a time: `change` derives the next value from the newest state when its turn comes. A failure (a stale
   * revision from another window, disk trouble) is logged and the view falls back to what Rust holds. Until Rust's
   * first snapshot arrives `state` is only the default, and saving it (with no revision to compare) would overwrite
   * the saved cities, so a change made that early waits and is applied to the loaded state instead.
   */
  save(change: (state: WeatherState) => WeatherState | null): Promise<boolean> {
    const run = this.#queue.then(async () => {
      await this.#whenLoaded();
      const base = this.state;
      const next = change(base);
      if (!next || JSON.stringify(next) === JSON.stringify(base)) return false;
      const section = this.#section();
      const expectedRevision = section ? Math.max(section.revision, this.#lastRevision) : null;
      this.#optimistic = { value: next, revision: null };
      try {
        const revision = Number(await invoke(IPC_COMMANDS.saveWeatherState, { value: next, expectedRevision }));
        this.#lastRevision = Number.isFinite(revision) ? revision : this.#lastRevision;
        this.#optimistic = { value: next, revision: Number.isFinite(revision) ? revision : null };
        this.#prune(next.cities);
        return true;
      } catch (error) {
        console.error('Island panel: saving the weather settings failed', error);
        this.#optimistic = null;
        return false;
      }
    });
    this.#queue = run.catch(() => undefined);
    return run;
  }
}
