import '../../../src/app.css';
import { emit } from '@tauri-apps/api/event';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import IslandPanelSurface from '../../../src/components/IslandPanelSurface.svelte';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';
import { seedSectionOnce } from '../support/mockRustUiState';
import { createFakePanelGeometry } from '../support/fakePanelGeometry';
import { placeTile } from '../support/mvt';
import { EVENTS } from '../../../src/ipc/events.js';
// Fixture-only: until `npm run bindings:generate` lands the constant, name the event the way contracts.rs will. The real constant
// wins (`??=`), and tests/movablePanelWiring.test.mjs pins that it exists in the generated bindings.
(EVENTS as Record<string, string>).panelGeometryPlaced ??= 'panel-geometry:placed';
import { LONDON, SEATTLE, TOKYO, forecastFor, geocode, numberedCity, weatherFailure, weatherState } from '../../support/weatherFixtures';
import { PNG_1X1, newsArticle, newsFailure, newsFeed, newsState } from '../../support/newsFixtures';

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
// News tab (`?tab=news` opens on it): `news_feed` answers by `?news=ok|offline|failed|empty|loading|stale|partial|garbage|nolocal`
//   (`loading` never answers until `fixture.setNews(mode)` is called; `stale` is the previous feed with `stale: true`; `partial` lists a
//   failed outlet; also switchable at runtime with `fixture.setNews(mode)`). `news_article` answers by `?article=ok|partial|mixed|paywall|
//   unsupported|offline|slow` (`partial` = the feed summary only, with `partial: true`; `mixed` = full, partial and a rare unsupported
//   by story id; runtime `fixture.setArticle(mode)`), `news_image` a 1x1 PNG, `news_open_original` / `news_copy_link` only record.
//   `?newsState=<json>` seeds the saved `news` section; `fixture.newsState()` returns it; `fixture.calls('news_feed' | 'news_article' |
//   'news_image' | 'news_open_original' | 'news_copy_link' | 'save_news_state' | 'news_add_outlet' | 'news_remove_outlet')` the recorded
//   arguments. `news_add_outlet(feedUrl)` and `news_remove_outlet(outletId)` are answered by the fake Rust in
//   tests/browser/support/mockRustUiState.ts (they write the saved `customOutlets`): the address picks the outcome (not https or a
//   host containing "blocked" = invalidInput, "unreachable" = unreachable, "notafeed" = notAFeed, "slow" = 1.5 s, a repeat =
//   duplicateOutlet, a sixth = tooManyOutlets); the feed then lists the saved custom outlets as `custom: true`.
// Movable + resizable panel: `set_panel_geometry { request: { centerX, width, height, commit } }` is answered by the fake Rust
// in tests/browser/support/fakePanelGeometry.ts (clamps like the contract, rejects malformed requests with `invalid`, which the spec
// treats as a defect). Accepted requests are in `fixture.requests()`, rejected ones in `fixture.rejected()`, the committed record in
// `fixture.saved()`; `fixture.reopen()` re-places the panel from that record and emits `panel-geometry:placed`. Rust would resize the
// OS window, so the spec stands in for it: `window.__rustResize(width, height)` (page.exposeFunction -> page.setViewportSize).
// Radar: `weather_radar_frames` (`?radar=ok|offline|error|slow|none|notiles`) and `weather_map_resource { url }` (see mapResource below);
// `fixture.calls('weather_map_resource')` records every jsmap:// url the map asked for.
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
// `?radarSplit=<n>` seeds the saved radar / graph split (any number, so 0 / 1.5 exercise the invalid-value path).
const seededSplit = params.get('radarSplit');
if (seededCities.length || params.get('tab') === 'weather' || params.get('tab') === 'news' || params.get('units') || seededSplit !== null) {
  seedSectionOnce('weather', weatherState({
    cities: seededCities,
    units: (params.get('units') as 'auto' | 'metric' | 'imperial' | null) ?? 'metric',
    lastTab: params.get('tab') === 'weather' ? 'weather' : params.get('tab') === 'news' ? 'news' : 'media',
    ...(seededSplit !== null ? { radarSplit: Number(seededSplit) } : {})
  }));
}

// Radar map (MapLibre + OpenFreeMap vector tiles + RainViewer frames): every `jsmap://` request the map makes arrives as
// `weather_map_resource { url }` and is answered with raw bytes, exactly like the Rust command (an ArrayBuffer or Uint8Array).
// The planet TileJSON points at jsmap://ofm/planet/<ver>/{z}/{x}/{y}.pbf; every tile is the same tiny MVT with one `place`
// feature named in several languages; glyph ranges are empty; rv/ tiles are solid magenta so the spec can find "rain" in a screenshot.
// `?radar=notiles` makes every rv/ tile fail; `?webgl=off` makes `getContext('webgl2')` return null (no GPU).
const radarMode = params.get('radar') ?? 'ok';
if (params.get('webgl') === 'off') {
  const original = HTMLCanvasElement.prototype.getContext;
  HTMLCanvasElement.prototype.getContext = function (this: HTMLCanvasElement, kind: string, ...rest: unknown[]) {
    if (kind === 'webgl2' || kind === 'webgl' || kind === 'experimental-webgl') return null;
    return (original as (...args: unknown[]) => unknown).call(this, kind, ...rest);
  } as typeof original;
}
const OFM_VERSION = '20261201_000000_pt';
const magentaPng = (async () => {
  const canvas = new OffscreenCanvas(256, 256);
  const context = canvas.getContext('2d')!;
  context.fillStyle = '#ff00ff';
  context.fillRect(0, 0, 256, 256);
  return new Uint8Array(await (await canvas.convertToBlob({ type: 'image/png' })).arrayBuffer());
})();
const exact = (value: Uint8Array) => value.buffer.slice(value.byteOffset, value.byteOffset + value.byteLength) as ArrayBuffer;
async function mapResource(url: string): Promise<ArrayBuffer | Uint8Array> {
  if (!url.startsWith('jsmap://')) throw { code: 'invalid', message: 'bad map resource' };
  const path = url.slice('jsmap://'.length);
  if (path === 'ofm/planet') {
    return exact(new TextEncoder().encode(JSON.stringify({
      tilejson: '3.0.0', tiles: [`jsmap://ofm/planet/${OFM_VERSION}/{z}/{x}/{y}.pbf`], minzoom: 0, maxzoom: 14
    })));
  }
  if (path.startsWith(`ofm/planet/${OFM_VERSION}/`) && /^ofm\/planet\/\d{8}_\d{6}_pt\/\d+\/\d+\/\d+\.pbf$/.test(path)) return exact(placeTile());
  // Strict like Rust parse_map_resource: the font stack is percent-encoded (%20), a literal space is rejected.
  if (/^ofm\/fonts\/Noto%20Sans%20(Regular|Bold)\/\d+-\d+\.pbf$/.test(path)) return new Uint8Array(0);
  if (/^rv\/[0-9a-f]{1,32}\/\d+\/\d+\/\d+$/.test(path)) {
    if (radarMode === 'notiles') throw weatherFailure('offline');
    return exact(await magentaPng);
  }
  throw { code: 'invalid', message: `unexpected map resource ${url}` };
}
let forecastMode = params.get('forecast') ?? 'ok';
// News fixtures: see the header comment (`?news=`, `?article=`, `?newsState=`).
let newsMode = params.get('news') ?? 'ok';
let articleMode = params.get('article') ?? 'ok';
/** What Rust returns when only the feed summary could be shown: status ok, `partial`, one paragraph (plan 15, P3-A1). */
const PARTIAL_ARTICLE = {
  partial: true,
  byline: null,
  dek: null,
  summary: [],
  readMinutes: 1,
  blocks: [{ kind: 'paragraph' as const, spans: [{ kind: 'text' as const, text: 'The council approved the tunnel plan on Tuesday after a long debate about cost and traffic.' }] }]
};
let releaseNews: Array<() => void> = [];
const seededNews = params.get('newsState');
if (seededNews) seedSectionOnce('news', newsState(JSON.parse(seededNews)));
const newsAnswer = (): unknown => {
  const nowMs = Date.now();
  const saved = (uiState().section('news') as { value: { customOutlets?: Array<{ id: string; name: string }> } | null } | null)?.value;
  const customOutlets = (saved?.customOutlets ?? []).map(({ id, name }) => ({ id, name }));
  switch (newsMode) {
    case 'offline': throw newsFailure('offline');
    case 'failed': throw newsFailure('badResponse');
    case 'garbage': return { stories: 'none' };
    case 'empty': return newsFeed({ nowMs, only: [], customOutlets });
    case 'stale': return newsFeed({ nowMs: nowMs - 25 * 60_000, stale: true, customOutlets });
    case 'partial': return newsFeed({ nowMs, failedOutlets: ['orbit'], customOutlets });
    case 'nolocal': return newsFeed({ nowMs, localRegion: null, only: [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 14], customOutlets });
    default: return newsFeed({ nowMs, customOutlets });
  }
};
const searchDelay = Number(params.get('searchDelay') ?? 0);
const offsets: Array<[number, number, string]> = [[SEATTLE.latitude, -28800, SEATTLE.timezone], [TOKYO.latitude, 32400, TOKYO.timezone], [LONDON.latitude, 0, LONDON.timezone]];

const { feed, handle } = createBridgeFeed('island-panel', {
  media: { session: params.get('empty') === '1' ? null : session() },
  'system-status': status()
}, {});

const ledger: Array<{ command: string; args: unknown }> = [];
const fake = createFakePanelGeometry({
  label: 'island-panel', anchorLabel: 'Island', anchorCenterX: 960,
  bounds: { minWidth: 380, minHeight: 600, maxWidth: 1600, maxHeight: 1200, defaultWidth: 380, defaultHeight: 600 },
  // A tall work area, so the table maximum (1600x1200) is reachable; the real work area clamps below it.
  workBottom: 1280
});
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
    case 'set_panel_geometry': return fake.handle(payload as never);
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
    case 'weather_radar_frames': {
      // ?radar=ok (default) | offline | error | slow (1.5 s) | none (no frames). `?radar=notiles` answers frames normally; its rv/ tiles throw.
      if (radarMode === 'offline') throw weatherFailure('offline');
      if (radarMode === 'error') throw weatherFailure('badResponse');
      const now = Math.floor(Date.now() / 1000);
      const frames = radarMode === 'none' ? [] : Array.from({ length: 6 }, (_, i) => ({ time: now - (5 - i) * 600, id: `a1b2c3d4e5f6${String(i).padStart(4, '0')}` }));
      return radarMode === 'slow' ? new Promise((resolve) => setTimeout(() => resolve(frames), 1500)) : frames;
    }
    case 'weather_map_resource': return mapResource(String(payload.url ?? ''));
    case 'news_feed': {
      if (newsMode === 'loading') return new Promise((resolve, reject) => releaseNews.push(() => { try { resolve(newsAnswer()); } catch (error) { reject(error); } }));
      return newsAnswer();
    }
    case 'news_article': {
      if (articleMode === 'offline') throw newsFailure('offline');
      if (articleMode === 'slow') return new Promise((resolve) => setTimeout(() => resolve(newsArticle('ok')), 1500));
      if (articleMode === 'partial') return newsArticle('ok', PARTIAL_ARTICLE);
      if (articleMode === 'mixed') {
        // The ladder's real mix (plan 15, P3-A3): most stories are full, some only the feed's text, a rare one nothing at all.
        const n = Number.parseInt(String(payload.storyId ?? '0'), 16);
        if (n % 6 === 0) return newsArticle('unsupported');
        return n % 3 === 0 ? newsArticle('ok', PARTIAL_ARTICLE) : newsArticle('ok');
      }
      return newsArticle(articleMode === 'paywall' || articleMode === 'unsupported' ? articleMode : 'ok');
    }
    case 'news_image': return PNG_1X1;
    case 'news_open_original':
    case 'news_copy_link': return undefined;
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
  /** Accepted `set_panel_geometry` requests in order / requests the fake Rust rejected / the committed record / reopen. */
  requests: () => fake.requests(),
  rejected: () => fake.rejected(),
  saved: () => fake.saved(),
  seedSaved: (record: { width: number; height: number; centerX?: number } | null) => fake.seed(record),
  setWorkArea: (left: number, right: number) => fake.setWorkArea(left, right),
  reopen: () => fake.reopen(),
  /** The `audio-peak` feed: one linear peak per frame (what Rust sends at ~30 Hz while held). */
  publishPeak: (peak: unknown) => feed.publish('audio-peak', { peak }),
  failPeak: (code: 'unavailable' | 'too_large' | 'failed' | null) => feed.fail('audio-peak', code),
  subscribers: (topic: string) => feed.subscribers(topic).length,
  /** The `weather` section value Rust holds (what the panel saved). */
  weatherState: () => (uiState().section('weather' as never) as { value: unknown } | null)?.value ?? null,
  /** Switch the forecast behaviour at runtime: ok | offline | error | slow | garbage. */
  setForecast: (mode: string) => { forecastMode = mode; },
  /** The `news` section value Rust holds (what the panel saved). */
  newsState: () => (uiState().section('news') as { value: unknown } | null)?.value ?? null,
  /** Switch the feed behaviour at runtime (and answer every pending `loading` request): ok | offline | failed | empty | loading | stale | partial | garbage | nolocal. */
  setNews: (mode: string) => { newsMode = mode; const pending = releaseNews; releaseNews = []; pending.forEach((answer) => answer()); },
  /** Switch the article behaviour at runtime: ok | partial | mixed | paywall | unsupported | offline | slow. */
  setArticle: (mode: string) => { articleMode = mode; },
  /** Mirrors Rust showing / hiding the window. */
  open: () => emit('island-panel:open'),
  closed: () => emit('island-panel:closed')
};

mount(IslandPanelSurface, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
await emit('island-panel:open');
await fake.placed();
document.documentElement.dataset.ready = 'true';
