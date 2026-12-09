// Shared helpers for the island weather radar specs (MapLibre GL JS + OpenFreeMap vector tiles + RainViewer frames).
// The fixture (tests/browser/island-panel/main.ts) answers every `weather_map_resource { url }` call; these helpers read
// those recorded calls and the rendered map the way a user sees it (wrapper attributes, screenshot pixels).
import { decodePng } from './png.mjs';

/** Software WebGL for headless Edge/Chrome without a GPU (verified: webgl2 is available with and without these). */
export const GL_ARGS = ['--enable-unsafe-swiftshader', '--use-angle=swiftshader'];

export const WEATHER = '?cities=seattle,tokyo,london&tab=weather';
export const MAP = '[data-testid="weather-radar-map"]';

/** Every url shape the map may request (the Rust command accepts exactly these; anything else is a defect). */
export const URL_GRAMMAR = {
  planet: /^jsmap:\/\/ofm\/planet$/,
  vector: /^jsmap:\/\/ofm\/planet\/\d{8}_\d{6}_pt\/(\d+)\/(\d+)\/(\d+)\.pbf$/,
  font: /^jsmap:\/\/ofm\/fonts\/Noto%20Sans%20(?:Regular|Bold)\/(\d+)-(\d+)\.pbf$/,
  radar: /^jsmap:\/\/rv\/([0-9a-f]{1,32})\/(\d+)\/(\d+)\/(\d+)$/,
};
export const matchesGrammar = (url) => Object.values(URL_GRAMMAR).some((pattern) => pattern.test(url) && url.length <= 200);

export const resources = (page) => page.evaluate(() => window.fixture.calls('weather_map_resource').map((call) => call.args.url));
export const frameCalls = (page) => page.evaluate(() => window.fixture.calls('weather_radar_frames').length);
export const radarTiles = async (page) => (await resources(page))
  .map((url) => URL_GRAMMAR.radar.exec(url))
  .filter(Boolean)
  .map(([, id, z, x, y]) => ({ id, z: Number(z), x: Number(x), y: Number(y) }));
export const glyphUrls = async (page) => (await resources(page)).filter((url) => url.startsWith('jsmap://ofm/fonts/'));
export const vectorTiles = async (page) => (await resources(page))
  .map((url) => URL_GRAMMAR.vector.exec(url))
  .filter(Boolean)
  .map(([, z, x, y]) => ({ z: Number(z), x: Number(x), y: Number(y) }));

export const map = (page) => page.getByTestId('weather-radar-map');
export const zoomOf = async (page) => Number(await map(page).getAttribute('data-zoom'));
export const waitZoom = (page, expected, timeout = 5000) => page.waitForFunction(
  ([selector, want]) => document.querySelector(selector)?.getAttribute('data-zoom') === String(want), [MAP, expected], { timeout });

/** The map is ready when its canvas exists, the wrapper reports a zoom and the first radar tile was requested. */
export async function waitMapReady(page, { tiles = true } = {}) {
  await page.waitForFunction((selector) => {
    const wrapper = document.querySelector(selector);
    return Boolean(wrapper?.querySelector('canvas') && wrapper.getAttribute('data-zoom'));
  }, MAP, { timeout: 15000 });
  if (tiles) await page.waitForFunction(() => window.fixture.calls('weather_map_resource').some((call) => /\/\d+\/\d+\/\d+\.pbf$/.test(call.args.url)), null, { timeout: 15000 });
}

export const webglAvailable = (page) => page.evaluate(() => Boolean(document.createElement('canvas').getContext('webgl2')));

/** Screenshot pixels of the map canvas only (no DOM overlays, no marker). */
export async function canvasPixels(page) {
  // An element screenshot captures DOM overlays drawn over the canvas (marker, zoom buttons, play bar, credit chip): hide them so only
  // map pixels are measured.
  const buffer = await page.locator(`${MAP} canvas`).first().screenshot({
    style: '.weather-radar-zoom,.weather-radar-bar,.weather-radar-marker,.weather-radar-note,.weather-radar-credits,.weather-radar-credit,.weather-radar-state{visibility:hidden!important}'
  });
  return decodePng(buffer);
}
const scan = (image, test) => {
  let hits = 0;
  for (let y = 0; y < image.height; y += 2) for (let x = 0; x < image.width; x += 2) if (test(image.pixel(x, y))) hits += 1;
  return hits;
};
/** RainViewer fixture tiles are solid magenta at ~85 % opacity over a near-black map. */
export const isMagenta = ([r, g, b]) => r > 150 && b > 150 && g < 90;
/** Label text is #c9d2e3: far brighter than every fill, boundary and road colour of the greyscale style. */
export const isLabelInk = ([r, g, b]) => r > 140 && g > 140 && b > 140;
export const magentaPixels = async (page) => scan(await canvasPixels(page), isMagenta);
export const labelPixels = async (page) => scan(await canvasPixels(page), isLabelInk);

/** Poll `read` until `accept(value)` holds (screenshots cannot be awaited with waitForFunction). */
export async function pollUntil(read, accept, { timeout = 12000, interval = 200, message = 'condition' } = {}) {
  const deadline = Date.now() + timeout;
  let value;
  while (Date.now() < deadline) {
    value = await read();
    if (accept(value)) return value;
    await new Promise((resolve) => setTimeout(resolve, interval));
  }
  throw new Error(`Timed out waiting for ${message}; last value: ${JSON.stringify(value)}`);
}

/** Collect Content-Security-Policy violations of the page (the fixture injects the packaged app's CSP). */
export const trackCsp = (page) => page.addInitScript(() => {
  window.__csp = [];
  document.addEventListener('securitypolicyviolation', (event) => window.__csp.push(`${event.violatedDirective} ${event.blockedURI}`));
});
export const cspViolations = (page) => page.evaluate(() => window.__csp ?? []);
