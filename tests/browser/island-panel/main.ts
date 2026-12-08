import '../../../src/app.css';
import { emit } from '@tauri-apps/api/event';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import IslandPanelSurface from '../../../src/components/IslandPanelSurface.svelte';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';
import { seedSectionOnce } from '../support/mockRustUiState';
import { LONDON, SEATTLE, TOKYO, forecastFor, geocode, numberedCity, weatherFailure, weatherState } from '../../support/weatherFixtures';

// Island panel journey: the PRODUCTION IslandPanelSurface behind the real @tauri-apps/api transport, as window `island-panel`.
// Mocked: the `media` and `system-status` feeds (frames pushed by the spec through `window.fixture`) and every command (recorded
// in `fixture.ledger`). `?empty=1` starts with no session, `?cpu=<n|null>` / `?mem=<n|null>` seed the metrics, `?controlFails=1`
// makes `media_control` reject. D1 duotone: `?art=1` adds an app icon, art URL and palette to the session (`&pal=white` seeds a
// white-cover palette for the contrast stress), `?icon=1` only the app icon, `?paused=1` starts paused. The `audio-peak` feed is
// pushed through `fixture.publishPeak(n)` / failed through `fixture.failPeak(code)`; the spec routes `http://icon.localhost/*`
// (art and icon URLs) to placeholder images. Real: layout, focus, clicks, keyboard and the production stylesheets.
// Carousel + weather: the `weather` UI-state section lives in the shared mock Rust document (seeded once, so a reload keeps what
// the page saved) and is written only through `save_weather_state` (the panel has no `save_ui_state` grant).
//   `?tab=weather` seeds lastTab 'weather'; `?cities=seattle,tokyo,london` seeds those saved cities (default none), `?cities=ten`
//   seeds ten; `?units=metric|imperial|auto` (default metric); `?forecast=ok|offline|error|slow|garbage` picks the forecast
//   behaviour (switchable at runtime with `fixture.setForecast(mode)`); `?aqi=null` drops the air quality; `?searchDelay=<ms>`.
//   `fixture.weatherState()` returns the stored section value, `fixture.calls('weather_forecast' | 'weather_search_cities' |
//   'save_weather_state')` the recorded arguments.
// Resizable panel: `resize_island_panel { request: { width, height, commit } }` is validated like Rust (whole numbers, 380..760 x
// 600..900, boolean commit; anything else rejects with `invalid`, which the spec treats as a defect) and recorded in
// `fixture.resizes()` (accepted requests, in order) / `fixture.resizeRejected()`. Rust would then resize the OS window, so the
// spec stands in for it: it exposes `window.__rustResize(width, height)` (page.exposeFunction -> page.setViewportSize) and the
// harness calls it for every accepted request, exactly as the window follows `set_size`.
const params = new URLSearchParams(location.search);
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';
const metric = (name: string, fallback: number | null) => {
  const raw = params.get(name);
  if (raw === null) return fallback;
  return raw === 'null' ? null : Number(raw);
};

const ICON_URL = `http://icon.localhost/${'a'.repeat(32)}`;
const ART_URL = `http://icon.localhost/${'0123456789abcdef'.repeat(2)}`;
const withArt = params.get('art') === '1';
const withIcon = withArt || params.get('icon') === '1';
const palette = params.get('pal') === 'white'
  ? { dominant: '#ffffff', secondary: '#e6e6e6' }
  : { dominant: '#e8553a', secondary: '#1a3c8f' };
const session = (over: Record<string, unknown> = {}) => ({
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album',
  status: params.get('paused') === '1' ? 'paused' : 'playing',
  canPlayPause: true, canNext: true, canPrevious: true,
  appIconUrl: withIcon ? ICON_URL : '', artUrl: withArt ? ART_URL : '', artPalette: withArt ? palette : null, ...over
});
const status = () => ({
  battery: null, network: { state: 'connected', kind: 'wifi' },
  cpuPercent: metric('cpu', 23), memoryPercent: metric('mem', 41), disk: null
});

const CITY_BY_NAME = { seattle: SEATTLE, tokyo: TOKYO, london: LONDON } as const;
const cityParam = params.get('cities');
const seededCities = cityParam === 'ten'
  ? Array.from({ length: 10 }, (_, index) => numberedCity(index + 1))
  : (cityParam ?? '').split(',').map((name) => CITY_BY_NAME[name.trim() as keyof typeof CITY_BY_NAME]).filter(Boolean);
if (seededCities.length || params.get('tab') === 'weather' || params.get('units')) {
  seedSectionOnce('weather', weatherState({
    cities: seededCities,
    units: (params.get('units') as 'auto' | 'metric' | 'imperial' | null) ?? 'metric',
    lastTab: params.get('tab') === 'weather' ? 'weather' : 'media'
  }));
}
let forecastMode = params.get('forecast') ?? 'ok';
const searchDelay = Number(params.get('searchDelay') ?? 0);
const offsets: Array<[number, number, string]> = [[SEATTLE.latitude, -28800, SEATTLE.timezone], [TOKYO.latitude, 32400, TOKYO.timezone], [LONDON.latitude, 0, LONDON.timezone]];

const { feed, handle } = createBridgeFeed('island-panel', {
  media: { session: params.get('empty') === '1' ? null : session() },
  'system-status': status()
}, {});

const ledger: Array<{ command: string; args: unknown }> = [];
const resizes: Array<{ width: number; height: number; commit: boolean }> = [];
const resizeRejected: unknown[] = [];
mockWindows('island-panel');
mockIPC((command, args) => {
  const payload = (args ?? {}) as Record<string, any>;
  if (!['subscribe_state', 'ack_state', 'unsubscribe_state'].includes(command)) ledger.push({ command, args: structuredClone(payload) });
  const handled = handle(command, payload);
  if (handled !== NOT_HANDLED) return handled;
  switch (command) {
    case 'media_control':
      if (params.get('controlFails') === '1') throw { code: 'unavailable', message: 'no session' };
      return undefined;
    case 'hide_island_panel': return undefined;
    case 'resize_island_panel': {
      const request = payload.request as { width?: unknown; height?: unknown; commit?: unknown } | undefined;
      const { width, height, commit } = request ?? {};
      const whole = (value: unknown, min: number, max: number) => typeof value === 'number' && Number.isInteger(value) && value >= min && value <= max;
      if (!whole(width, 380, 760) || !whole(height, 600, 900) || typeof commit !== 'boolean') {
        resizeRejected.push(structuredClone(payload.request));
        throw { code: 'invalid', message: 'panel size out of range' };
      }
      resizes.push({ width: width as number, height: height as number, commit });
      void (window as unknown as { __rustResize?: (w: number, h: number) => unknown }).__rustResize?.(width as number, height as number);
      return undefined;
    }
    case 'weather_search_cities': {
      const result = geocode(String(payload.query ?? ''));
      return searchDelay > 0 ? new Promise((resolve) => setTimeout(() => resolve(result), searchDelay)) : result;
    }
    case 'weather_forecast': {
      if (forecastMode === 'offline') throw weatherFailure('offline');
      if (forecastMode === 'error') throw weatherFailure('badResponse');
      if (forecastMode === 'garbage') return { current: 'rain' };
      const [, offsetSeconds, timezone] = offsets.find(([latitude]) => Math.abs(latitude - Number(payload.latitude)) < 0.001) ?? ([0, 0, 'UTC'] as [number, number, string]);
      const forecast = forecastFor({ nowMs: Date.now(), offsetSeconds, timezone, aqi: params.get('aqi') === 'null' ? null : 41 });
      return forecastMode === 'slow' ? new Promise((resolve) => setTimeout(() => resolve(forecast), 1500)) : forecast;
    }
    default: return undefined;
  }
}, { shouldMockEvents: true });

uiState().start();

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  ledger,
  calls: (command: string) => ledger.filter((entry) => entry.command === command),
  publishMedia: (payload: unknown) => feed.publish('media', payload),
  publishStatus: (payload: unknown) => feed.publish('system-status', payload),
  failMedia: (code: 'unavailable' | 'too_large' | 'failed' | null) => feed.fail('media', code),
  /** Accepted `resize_island_panel` requests in order / requests the fake Rust rejected as out of range. */
  resizes: () => resizes.map((request) => ({ ...request })),
  resizeRejected: () => structuredClone(resizeRejected),
  /** The `audio-peak` feed: one linear peak per frame (what Rust sends at ~30 Hz while held). */
  publishPeak: (peak: unknown) => feed.publish('audio-peak', { peak }),
  failPeak: (code: 'unavailable' | 'too_large' | 'failed' | null) => feed.fail('audio-peak', code),
  subscribers: (topic: string) => feed.subscribers(topic).length,
  /** The `weather` section value Rust holds (what the panel saved). */
  weatherState: () => (uiState().section('weather' as never) as { value: unknown } | null)?.value ?? null,
  /** Switch the forecast behaviour at runtime: ok | offline | error | slow | garbage. */
  setForecast: (mode: string) => { forecastMode = mode; },
  /** Mirrors Rust showing / hiding the window. */
  open: () => emit('island-panel:open'),
  closed: () => emit('island-panel:closed')
};

mount(IslandPanelSurface, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
await emit('island-panel:open');
document.documentElement.dataset.ready = 'true';
