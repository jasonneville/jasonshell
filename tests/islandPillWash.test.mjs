// Island pill wash palette (RED until src/features/island/pillWash.ts exists).
//   pillWash(page, ctx) -> { hi, lo, accent } with ctx = { session, weather, takeover }
//   (weather = { weatherCode, isDay } | null; takeover = 'cpu' | 'memory' | 'both' | null)
// Contract: white glance text >= 4.5:1 and the accent >= 3:1 against BOTH stops of EVERY wash (duotone.ts luminance).
import assert from 'node:assert/strict';
import test from 'node:test';
import { contrastRatio } from '../dist-tests/features/island/duotone.js';
import { pillWash } from '../dist-tests/features/island/pillWash.js';

const PAGES = ['media', 'weather'];
const session = (over = {}) => ({
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
  canPlayPause: true, canNext: true, canPrevious: true, ...over
});
const wx = (over = {}) => ({ cityName: 'Seattle', tempC: 18, weatherCode: 3, isDay: true, fetchedAtMs: 1_700_000_000_000, ...over });

const WHITE = '#ffffff';
const assertWash = (label, wash) => {
  for (const key of ['hi', 'lo', 'accent']) assert.match(wash[key], /^#[0-9a-f]{6}$/i, `${label}: ${key} is #rrggbb`);
  for (const stop of [wash.hi, wash.lo]) {
    assert.ok(contrastRatio(WHITE, stop) >= 4.5, `${label}: white text on ${stop} is ${contrastRatio(WHITE, stop).toFixed(2)}:1`);
    assert.ok(contrastRatio(wash.accent, stop) >= 3, `${label}: accent ${wash.accent} on ${stop} is ${contrastRatio(wash.accent, stop).toFixed(2)}:1`);
  }
};
const washCtx = (over = {}) => ({ session: session(), weather: wx(), takeover: null, ...over });

test('every wash keeps white glance text >= 4.5:1 and the accent >= 3:1 against BOTH stops', () => {
  const palettes = [
    null,
    { dominant: '#ffffff', secondary: '#ffffff' },
    { dominant: '#00ffff', secondary: '#ffff00' },
    { dominant: '#ff00ff', secondary: '#000000' },
    { dominant: '#e8553a', secondary: '#1a3c8f' }
  ];
  for (const artPalette of palettes) {
    assertWash(`media ${JSON.stringify(artPalette)}`, pillWash('media', washCtx({ session: session({ artPalette }) })));
  }
  for (const appName of ['Spotify', '', 'Ünïcode ♪', 'x'.repeat(300)]) {
    assertWash(`media app ${appName.slice(0, 6)}`, pillWash('media', washCtx({ session: session({ appName, artPalette: null }) })));
  }
  assertWash('media idle', pillWash('media', washCtx({ session: null })));
  for (const weatherCode of [0, 1, 2, 3, 45, 48, 51, 61, 71, 80, 85, 95, 99, 1234, -1]) {
    for (const isDay of [true, false]) {
      assertWash(`weather ${weatherCode}/${isDay}`, pillWash('weather', washCtx({ weather: wx({ weatherCode, isDay }) })));
    }
  }
  assertWash('weather without data', pillWash('weather', washCtx({ weather: null })));
  for (const takeover of ['cpu', 'memory', 'both']) {
    for (const page of PAGES) assertWash(`takeover ${takeover} on ${page}`, pillWash(page, washCtx({ takeover })));
  }
});

test('the takeover wash is red for cpu/both and amber for memory, distinct from the page wash', () => {
  const channels = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  const [cr, cg, cb] = channels(pillWash('weather', washCtx({ takeover: 'cpu' })).hi);
  assert.ok(cr > cg && cr > cb, 'cpu takeover leans red');
  const [br, bg, bb] = channels(pillWash('weather', washCtx({ takeover: 'both' })).hi);
  assert.ok(br > bg && br > bb, 'both takeover leans red');
  const [mr, mg, mb] = channels(pillWash('weather', washCtx({ takeover: 'memory' })).hi);
  assert.ok(mr > mb && mg > mb && Math.abs(mr - mg) < Math.abs(mr - mb), 'memory takeover leans amber');
  assert.notDeepEqual(pillWash('weather', washCtx({ takeover: 'cpu' })), pillWash('weather', washCtx()));
});

test('the media wash follows the art palette and idle media is neutral', () => {
  const a = pillWash('media', washCtx({ session: session({ artPalette: { dominant: '#e8553a', secondary: '#1a3c8f' } }) }));
  const b = pillWash('media', washCtx({ session: session({ artPalette: { dominant: '#38e0c8', secondary: '#0f6f8a' } }) }));
  assert.notDeepEqual(a, b);
  const idle = pillWash('media', washCtx({ session: null }));
  assert.notDeepEqual(idle, a);
});
