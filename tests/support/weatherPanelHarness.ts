// Island panel + weather harness for component tests: one fake state feed serving `media`, `system-status` and `ui-state`
// (with the Rust-owned `weather` section), plus recording handlers for the three weather commands. The panel window has NO
// `save_ui_state` grant: that command throws here, and a test asserts it is never called.
import { vi } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { setUiStateClientForTests, uiState } from '../../src/lib/uiState';
import { createFakeStateFeed, type FakeStateFeed } from './mockStateFeed';
import { createMockEvents, createMockIpc } from './mockIpc';
import { forecastFor, geocode, weatherState, type WeatherCityWire, type WeatherStateWire } from './weatherFixtures';
import { tauriMocks } from '../components/setup';

export const session = (over: Record<string, unknown> = {}) => ({
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
  canPlayPause: true, canNext: true, canPrevious: true, ...over
});
export const media = (over: Record<string, unknown> | null = {}) => ({ session: over === null ? null : session(over) });
export const systemStatus = () => ({ battery: null, network: { state: 'connected', kind: 'wifi' }, cpuPercent: 23, memoryPercent: 41, disk: null });

type Handler = (args: Record<string, any>) => unknown;
const SECTIONS = ['preferences', 'themes', 'launcherOrder', 'controlOrder', 'searchUsage', 'searchPanel', 'weather'] as const;

export interface WeatherHarness {
  server: FakeStateFeed;
  ipc: ReturnType<typeof createMockIpc>;
  events: ReturnType<typeof createMockEvents>;
  /** Replace the handler for a weather command (default: succeed). */
  onForecast(handler: Handler): void;
  onSearch(handler: Handler): void;
  failSave(error: unknown): void;
  /** Current stored `weather` section value / revision (what Rust holds). */
  stored(): WeatherStateWire | null;
  revision(): number;
  /** As if an earlier run (or another window) saved this state. */
  seed(state: WeatherStateWire | null): void;
  calls(command: string): Record<string, any>[];
  saves(): WeatherStateWire[];
  /** Deliver the held `ui-state` frame (only with `holdUiState`). */
  releaseUiState(): void;
  stop(): void;
}

/** Call from `beforeEach`. `initialWeather` is stored before the panel first reads the feed. */
export function createWeatherHarness(initial: { weather?: WeatherStateWire | null; media?: unknown; holdUiState?: boolean } = {}): WeatherHarness {
  stopHarness?.();
  resetStateFeedsForTests();
  setUiStateClientForTests(null);
  const doc = {
    revision: initial.weather ? 1 : 0,
    sections: Object.fromEntries(SECTIONS.map((name) => [name, { revision: 0, value: null as unknown }])) as Record<(typeof SECTIONS)[number], { revision: number; value: unknown }>
  };
  if (initial.weather) doc.sections.weather = { revision: 1, value: structuredClone(initial.weather) };
  const snapshot = () => structuredClone({ revision: doc.revision, readOnly: false, error: null, initial: doc.revision === 0, ...doc.sections });
  const server = createFakeStateFeed({ media: initial.media ?? media(), 'system-status': systemStatus(), 'ui-state': snapshot() });
  if (initial.holdUiState) server.hold('ui-state');
  const publish = () => server.publish('ui-state', snapshot());
  let forecast: Handler = ({ latitude, longitude }) => forecastFor({ ...(offsetFor(latitude, longitude)) });
  let search: Handler = ({ query }) => geocode(String(query));
  let saveFailure: unknown = null;
  const saved: WeatherStateWire[] = [];
  const events = createMockEvents();
  const ipc = createMockIpc({
    media_control: () => undefined,
    hide_island_panel: () => undefined,
    weather_search_cities: (args: Record<string, any>) => search(args),
    weather_forecast: (args: Record<string, any>) => forecast(args),
    save_weather_state: (args: Record<string, any>) => {
      if (saveFailure) { const error = saveFailure; saveFailure = null; throw error; }
      const { value, expectedRevision } = args as { value: WeatherStateWire; expectedRevision: number | null };
      if (typeof expectedRevision === 'number' && expectedRevision !== doc.sections.weather.revision) {
        throw Object.assign(new Error('Saved weather changed in another window; reload and retry'), { code: 'stale' });
      }
      doc.sections.weather = { revision: doc.sections.weather.revision + 1, value: structuredClone(value) };
      doc.revision += 1;
      saved.push(structuredClone(value));
      publish();
      return doc.sections.weather.revision;
    },
    // The island panel is not granted this command: any call is a defect and rejects like Rust would.
    save_ui_state: () => { throw Object.assign(new Error('Unauthorized caller for command save_ui_state'), { code: 'unauthorized' }); }
  } as never, { strict: false });
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, 'island-panel'));
  tauri.listen.mockImplementation(events.listen);
  // Every window follows Rust's `ui-state` feed (App.svelte starts the client); the panel reads its `weather` section.
  stopHarness = uiState().start();
  return {
    server, ipc, events,
    onForecast: (handler) => { forecast = handler; },
    onSearch: (handler) => { search = handler; },
    failSave: (error) => { saveFailure = error; },
    stored: () => (doc.sections.weather.value as WeatherStateWire | null),
    revision: () => doc.sections.weather.revision,
    seed(state) {
      doc.sections.weather = { revision: doc.sections.weather.revision + 1, value: state === null ? null : structuredClone(state) };
      doc.revision += 1;
      publish();
    },
    calls: (command) => ipc.argsOf(command as never) as Record<string, any>[],
    saves: () => saved,
    releaseUiState: () => server.release('ui-state'),
    stop: () => { stopHarness?.(); stopHarness = null; }
  };
}

let stopHarness: (() => void) | null = null;

const OFFSETS: Array<[number, number, number, string]> = [
  [47.6062, -122.3321, -28800, 'America/Los_Angeles'],
  [35.6895, 139.6917, 32400, 'Asia/Tokyo'],
  [51.5085, -0.1257, 0, 'Europe/London']
];
function offsetFor(latitude: number, longitude: number) {
  const hit = OFFSETS.find(([lat, lon]) => Math.abs(lat - latitude) < 0.001 && Math.abs(lon - longitude) < 0.001);
  return hit ? { offsetSeconds: hit[2], timezone: hit[3] } : { offsetSeconds: 0, timezone: 'UTC' };
}

/** Pin `Date` only (timers stay real so debounces and waitFor keep working). */
export function pinDate(ms: number) {
  if (!vi.isFakeTimers()) vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(ms);
}

export const stateWith = (cities: WeatherCityWire[], over: Partial<WeatherStateWire> = {}) => weatherState({ cities, ...over });
