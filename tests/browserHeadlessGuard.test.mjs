import assert from 'node:assert/strict';
import test from 'node:test';
import { assertHeadlessBrowser, connectPage } from './browser/custom-themes/cdp.mjs';
import { launchBrowser } from './browser/support/browser.mjs';

const EP = 'http://127.0.0.1:9';
const chromeHeadless = { Browser: 'HeadlessChrome/148.0.7778.97', 'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/148.0.0.0 Safari/537.36' };
// Observed from system Edge 158 started with --headless=new: Browser stays "Edg/..", UA carries HeadlessChrome.
const edgeHeadless = { Browser: 'Edg/158.0.4370.45', 'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/158.0.0.0 Safari/537.36 Edg/158.0.0.0' };
const edgeHeaded = { Browser: 'Edg/158.0.4370.45', 'User-Agent': 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36 Edg/158.0.0.0' };

test('headless Chrome and Edge version payloads are accepted', () => {
  assert.doesNotThrow(() => assertHeadlessBrowser(chromeHeadless, EP));
  assert.doesNotThrow(() => assertHeadlessBrowser(edgeHeadless, EP));
});

test('headed or malformed version payloads are rejected with start instructions', () => {
  for (const bad of [edgeHeaded, {}, null, undefined, 'HeadlessChrome', { 'User-Agent': 42 }]) {
    assert.throws(() => assertHeadlessBrowser(bad, EP), (error) => error.message.includes(EP) && error.message.includes('--headless=new') && error.message.includes('--user-data-dir'));
  }
});

test('connectPage refuses a headed browser before creating any target', async (t) => {
  const calls = [];
  t.mock.method(globalThis, 'fetch', async (url, init) => {
    calls.push(`${init?.method ?? 'GET'} ${url}`);
    return { json: async () => edgeHeaded };
  });
  await assert.rejects(connectPage(EP, 'http://localhost/x'), /not headless/);
  assert.deepEqual(calls, [`GET ${EP}/json/version`]);
});

test('connectPage refuses when /json/version is unreachable', async (t) => {
  t.mock.method(globalThis, 'fetch', async () => { throw new Error('ECONNREFUSED'); });
  await assert.rejects(connectPage(EP, 'http://localhost/x'), (error) => error.message.includes('cannot reach CDP endpoint') && error.message.includes(EP) && !/not headless/.test(error.message));
});

function installFakeWebSocket(t) {
  t.mock.property(globalThis, 'WebSocket', class {
    constructor() { setTimeout(() => this.onopen?.(), 0); }
    send(data) { const { id } = JSON.parse(data); setTimeout(() => this.onmessage?.({ data: JSON.stringify({ id, result: {} }) }), 0); }
    close() {}
  });
}

test('close() is idempotent: two calls send exactly one /json/close', async (t) => {
  installFakeWebSocket(t);
  const calls = [];
  t.mock.method(globalThis, 'fetch', async (url) => {
    calls.push(String(url));
    return { json: async () => (String(url).endsWith('/json/version') ? edgeHeadless : { id: 'T1', webSocketDebuggerUrl: 'ws://x' }) };
  });
  const page = await connectPage(EP, 'http://localhost/x');
  await page.close();
  await page.close();
  assert.equal(calls.filter((url) => url.includes('/json/close/')).length, 1);
});

test('a failed /json/close can be retried instead of being treated as closed', async (t) => {
  installFakeWebSocket(t);
  const calls = [];
  let failClose = true;
  t.mock.method(globalThis, 'fetch', async (url) => {
    calls.push(String(url));
    if (String(url).includes('/json/close/') && failClose) { failClose = false; throw new Error('boom'); }
    return { json: async () => (String(url).endsWith('/json/version') ? edgeHeadless : { id: 'T2', webSocketDebuggerUrl: 'ws://x' }) };
  });
  const page = await connectPage(EP, 'http://localhost/x');
  await assert.rejects(page.close(), /boom/);
  await page.close();
  await page.close();
  assert.equal(calls.filter((url) => url.includes('/json/close/')).length, 2);
});

test('launchBrowser forces headless even when callers pass headless:false', async () => {
  const seen = [];
  const fake = { close: async () => {} };
  await launchBrowser({ headless: false, args: ['--x'] }, async (options) => { seen.push(options); return fake; });
  assert.equal(seen.length, 1);
  assert.equal(seen[0].headless, true);
  assert.deepEqual(seen[0].args, ['--x']);
});
