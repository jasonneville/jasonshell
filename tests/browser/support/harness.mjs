// Spec harness: one browser per spec process, fixture servers from the shared pool, a Playwright trace per
// test (kept only on failure under test-results/browser/), a legacy-CDP adapter for the converted runners,
// and page-error capture so a thrown exception in a fixture fails the spec.
import { mkdirSync } from 'node:fs';
import { after, before } from 'node:test';
import { launchBrowser, resultsPath } from './browser.mjs';
import { closeFixtureServers, fixtureServer } from './servers.mjs';

let browser;

/**
 * Register once per spec file: launches the browser before the tests and tears everything down after. `options` are Playwright
 * launch options (e.g. `{ args: [...] }` so a spec can force software WebGL).
 */
export function useBrowser(options = {}) {
  before(async () => { browser = await launchBrowser(options); });
  after(async () => {
    await browser?.close();
    await closeFixtureServers();
  });
}

export const currentBrowser = () => browser;

/**
 * Runs `body({ page, context, base, origin, cdp, errors })` in a fresh context. Records a trace; on failure
 * saves trace.zip and failure.png into test-results/browser/<name>/ and rethrows.
 */
export async function withFixture(name, testName, options, body) {
  const { contextOptions = {}, pages = 1, failOnPageError = true } = options;
  const { base, origin } = await fixtureServer(name);
  const context = await browser.newContext({ viewport: { width: 1100, height: 800 }, ...contextOptions });
  // The native `icon` protocol does not exist in a plain browser: serve one placeholder image for every icon URL
  // so fixtures exercise the real renderer path (valid icon URL -> <img> loads) instead of the fallback glyph.
  await context.route(/^http:\/\/icon\.localhost\//, (route) => route.fulfill({
    status: 200,
    contentType: 'image/svg+xml',
    headers: { 'Cache-Control': 'no-store' },
    body: '<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><circle cx="8" cy="8" r="6" fill="dodgerblue"/></svg>'
  }));
  await context.tracing.start({ screenshots: true, snapshots: true, sources: false });
  const errors = [];
  const watch = (page) => page.on('pageerror', (error) => errors.push(String(error.stack ?? error)));
  const page = await context.newPage();
  watch(page);
  const slug = `${name}-${testName}`.replace(/[^a-z0-9]+/gi, '-').toLowerCase();
  let failed = false;
  try {
    const result = await body({ page, context, base, origin, errors, watch, newPage: async () => { const extra = await context.newPage(); watch(extra); return extra; } });
    if (failOnPageError && errors.length) throw new Error(`Uncaught page errors in ${name}:\n${errors.join('\n')}`);
    return result;
  } catch (error) {
    failed = true;
    mkdirSync(resultsPath(slug, 'x').replace(/x$/, ''), { recursive: true });
    await page.screenshot({ path: resultsPath(slug, 'failure.png'), fullPage: true }).catch(() => undefined);
    throw error;
  } finally {
    await context.tracing.stop(failed ? { path: resultsPath(slug, 'trace.zip') } : undefined).catch(() => undefined);
    await context.close();
  }
}

/** Mirrors the connectPage() API of the legacy ad-hoc runners on top of a Playwright page + CDP session. */
export async function legacyCdp(context, page) {
  const session = await context.newCDPSession(page);
  const errors = [];
  page.on('pageerror', (error) => errors.push({ text: String(error), exception: { description: String(error.stack ?? error) } }));
  return {
    errors,
    send: (method, params = {}) => session.send(method, params),
    evaluate: (expression) => page.evaluate(expression),
    wait: async (expression, timeout = 12_000) => {
      try {
        await page.waitForFunction(expression, undefined, { timeout, polling: 50 });
      } catch (error) {
        throw new Error(`Browser condition timed out: ${expression}\n${JSON.stringify(errors)}\n${error.message}`);
      }
    },
    close: () => page.close(),
  };
}

const KEY_NAMES = { ' ': 'Space' };
export const press = (page, key) => page.keyboard.press(KEY_NAMES[key] ?? key);
