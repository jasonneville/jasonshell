// Island pill pure helpers, "Pager + Wash" contract (RED until src/features/island/island.ts and pillWash.ts ship).
//
// island.ts (no DOM, no feed access):
//   ISLAND_ALERT_THRESHOLD = 85, ISLAND_ALERT_REARM = 80, ISLAND_TAKEOVER_MS = 4000
//   islandPillState(session), islandAlert(cpu, mem)                     unchanged
//   INITIAL_ALERT_TRACK = { cpu: false, memory: false, takeoverUntilMs: null }
//   nextAlertTrack(prev, cpu, memory, nowMs) -> track   (arm >= 85, disarm only < 80, null/NaN never arms and clears an
//       armed kind; a kind newly arming sets takeoverUntilMs = nowMs + 4000; pure, never mutates prev)
//   trackAlert(track) -> 'cpu' | 'memory' | 'both' | null
//   takeoverActive(track, nowMs) -> alert present && nowMs < takeoverUntilMs
//   islandAlertText(alert) -> 'CPU high' | 'Memory high' | 'High'
//   islandGlanceSay(page, ctx) with ctx = { session, hasCity, weather, units }  (units already resolved: 'metric'|'imperial';
//       weather = the island-glance `weather` object or null)
//   islandAriaLabel({ page, pages, say, alert }) -> `${Title}, ${i} of ${n}: ${say}.` [+ ` Alert: ...`] + ` Opens the island hub.`
//   restingPage(shared, sessionIdle) -> shared 'media' while idle becomes 'weather'
//   ringPercentText(value)                                              unchanged
// pillWash.ts is covered by tests/islandPillWash.test.mjs.
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  INITIAL_ALERT_TRACK,
  ISLAND_ALERT_REARM,
  ISLAND_ALERT_THRESHOLD,
  ISLAND_TAKEOVER_MS,
  islandAlert,
  islandAlertText,
  islandAriaLabel,
  islandGlanceSay,
  islandPillState,
  nextAlertTrack,
  restingPage,
  ringPercentText,
  takeoverActive,
  trackAlert
} from '../dist-tests/features/island/island.js';

const session = (over = {}) => ({
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
  canPlayPause: true, canNext: true, canPrevious: true, ...over
});
const wx = (over = {}) => ({ cityName: 'Seattle', tempC: 18, weatherCode: 3, isDay: true, fetchedAtMs: 1_700_000_000_000, ...over });
const ctx = (over = {}) => ({ session: session(), hasCity: true, weather: wx(), units: 'metric', ...over });
const PAGES = ['media', 'weather'];

test('thresholds and the takeover duration', () => {
  assert.equal(ISLAND_ALERT_THRESHOLD, 85);
  assert.equal(ISLAND_ALERT_REARM, 80);
  assert.equal(ISLAND_TAKEOVER_MS, 4000);
});

test('islandPillState maps the session to idle / playing / paused', () => {
  assert.equal(islandPillState(null), 'idle');
  assert.equal(islandPillState(session()), 'playing');
  for (const status of ['paused', 'stopped', 'changing', 'closed', 'opened', 'unknown']) {
    assert.equal(islandPillState(session({ status })), 'paused', status);
  }
});

test('islandAlert (panel ring) fires at exactly 85 and ignores unavailable values', () => {
  assert.equal(islandAlert(84, 84), null);
  assert.equal(islandAlert(85, 84), 'cpu');
  assert.equal(islandAlert(84, 85), 'memory');
  assert.equal(islandAlert(85, 85), 'both');
  assert.equal(islandAlert(null, null), null);
  assert.equal(islandAlert(Number.NaN, Number.NaN), null);
});

// ---------------------------------------------------------------------------------------- hysteresis + takeover
test('INITIAL_ALERT_TRACK is quiet', () => {
  assert.deepEqual(INITIAL_ALERT_TRACK, { cpu: false, memory: false, takeoverUntilMs: null });
  assert.equal(trackAlert(INITIAL_ALERT_TRACK), null);
  assert.equal(takeoverActive(INITIAL_ALERT_TRACK, 0), false);
});

test('nextAlertTrack arms at exactly 85 and never at 84', () => {
  assert.deepEqual(nextAlertTrack(INITIAL_ALERT_TRACK, 84, 84, 1000), INITIAL_ALERT_TRACK);
  const armed = nextAlertTrack(INITIAL_ALERT_TRACK, 85, 84, 1000);
  assert.equal(armed.cpu, true);
  assert.equal(armed.memory, false);
  assert.equal(armed.takeoverUntilMs, 5000);
  assert.equal(trackAlert(armed), 'cpu');
  assert.equal(trackAlert(nextAlertTrack(INITIAL_ALERT_TRACK, 10, 85, 0)), 'memory');
  assert.equal(trackAlert(nextAlertTrack(INITIAL_ALERT_TRACK, 99, 99, 0)), 'both');
});

test('hysteresis: an armed kind holds from 84 down to 80 and clears only below 80', () => {
  let track = nextAlertTrack(INITIAL_ALERT_TRACK, 90, 10, 0);
  for (const value of [84, 82, 80]) {
    track = nextAlertTrack(track, value, 10, 100);
    assert.equal(track.cpu, true, `${value} keeps the alert`);
  }
  track = nextAlertTrack(track, 79.9, 10, 200);
  assert.equal(track.cpu, false);
  assert.equal(trackAlert(track), null);
  // Not armed: 84 and 80 never arm.
  assert.equal(nextAlertTrack(INITIAL_ALERT_TRACK, 84, 80, 0).cpu, false);
});

test('hysteresis is per kind', () => {
  let track = nextAlertTrack(INITIAL_ALERT_TRACK, 90, 90, 0);
  track = nextAlertTrack(track, 82, 70, 10);
  assert.equal(trackAlert(track), 'cpu');
  track = nextAlertTrack(track, 70, 82, 20);
  assert.equal(trackAlert(track), null, 'cpu dropped below 80 and memory 82 was never armed');
});

test('a kind newly arming starts the 4 s takeover; staying armed does not restart it', () => {
  const first = nextAlertTrack(INITIAL_ALERT_TRACK, 90, 10, 1000);
  assert.equal(first.takeoverUntilMs, 5000);
  const still = nextAlertTrack(first, 95, 10, 3000);
  assert.equal(still.takeoverUntilMs, 5000, 'no restart while staying armed');
  const second = nextAlertTrack(still, 95, 90, 3500);
  assert.equal(second.takeoverUntilMs, 7500, 'memory arming later takes over again');
  const cleared = nextAlertTrack(second, 10, 10, 9000);
  const rearmed = nextAlertTrack(cleared, 91, 10, 20_000);
  assert.equal(rearmed.takeoverUntilMs, 24_000, 're-arming after a clear takes over again');
});

test('takeoverActive is true strictly before the deadline and only while an alert exists', () => {
  const track = nextAlertTrack(INITIAL_ALERT_TRACK, 90, 10, 1000);
  assert.equal(takeoverActive(track, 1000), true);
  assert.equal(takeoverActive(track, 4999), true);
  assert.equal(takeoverActive(track, 5000), false);
  assert.equal(takeoverActive(track, 9000), false);
  const cleared = nextAlertTrack(track, 10, 10, 2000);
  assert.equal(takeoverActive(cleared, 2500), false, 'no alert, no takeover');
});

test('null and NaN never arm, and an armed kind whose reading is unavailable clears', () => {
  assert.deepEqual(nextAlertTrack(INITIAL_ALERT_TRACK, null, null, 0), INITIAL_ALERT_TRACK);
  assert.deepEqual(nextAlertTrack(INITIAL_ALERT_TRACK, Number.NaN, Number.NaN, 0), INITIAL_ALERT_TRACK);
  const armed = nextAlertTrack(INITIAL_ALERT_TRACK, 90, 90, 0);
  const gone = nextAlertTrack(armed, null, Number.NaN, 10);
  assert.equal(trackAlert(gone), null);
});

test('nextAlertTrack is pure', () => {
  const prev = Object.freeze({ cpu: false, memory: false, takeoverUntilMs: null });
  const next = nextAlertTrack(prev, 99, 99, 5);
  assert.notEqual(next, prev);
  assert.deepEqual(prev, { cpu: false, memory: false, takeoverUntilMs: null });
});

test('islandAlertText uses words only', () => {
  assert.equal(islandAlertText('cpu'), 'CPU high');
  assert.equal(islandAlertText('memory'), 'Memory high');
  assert.equal(islandAlertText('both'), 'High');
});

// ------------------------------------------------------------------------------------------------ glance + name
test('islandGlanceSay for media: playing / paused / idle and the track-name fallbacks', () => {
  assert.equal(islandGlanceSay('media', ctx()), 'Playing Song by Artist');
  assert.equal(islandGlanceSay('media', ctx({ session: session({ status: 'paused' }) })), 'Paused Song by Artist');
  assert.equal(islandGlanceSay('media', ctx({ session: session({ status: 'stopped' }) })), 'Paused Song by Artist');
  assert.equal(islandGlanceSay('media', ctx({ session: session({ artist: '' }) })), 'Playing Song');
  assert.equal(islandGlanceSay('media', ctx({ session: session({ title: '', artist: '' }) })), 'Playing Spotify');
  assert.equal(islandGlanceSay('media', ctx({ session: null })), 'Nothing playing');
});

test('islandGlanceSay for weather: ready, imperial, rounding, no city, unavailable', () => {
  assert.equal(islandGlanceSay('weather', ctx()), '18 degrees, cloudy');
  assert.equal(islandGlanceSay('weather', ctx({ weather: wx({ tempC: 17.5 }) })), '18 degrees, cloudy');
  assert.equal(islandGlanceSay('weather', ctx({ units: 'imperial' })), '64 degrees, cloudy');
  assert.equal(islandGlanceSay('weather', ctx({ weather: wx({ weatherCode: 0, isDay: true }) })), '18 degrees, sunny');
  assert.equal(islandGlanceSay('weather', ctx({ weather: wx({ weatherCode: 0, isDay: false }) })), '18 degrees, clear');
  assert.equal(islandGlanceSay('weather', ctx({ weather: wx({ weatherCode: 95 }) })), '18 degrees, thunderstorm');
  assert.equal(islandGlanceSay('weather', ctx({ hasCity: false, weather: null })), 'Add a city');
  assert.equal(islandGlanceSay('weather', ctx({ hasCity: true, weather: null })), 'Unavailable');
});

test('islandGlanceSay never leaks NaN / undefined / null for hostile weather', () => {
  for (const weather of [wx({ tempC: Number.NaN }), wx({ weatherCode: 'x' }), wx({ tempC: Number.POSITIVE_INFINITY })]) {
    assert.doesNotMatch(islandGlanceSay('weather', ctx({ weather })), /NaN|undefined|null|Infinity/);
  }
});

test('islandAriaLabel: page, position, say, optional alert, then the hint', () => {
  assert.equal(
    islandAriaLabel({ page: 'media', pages: PAGES, say: 'Playing Song by Artist', alert: null }),
    'Media, 1 of 2: Playing Song by Artist. Opens the island hub.'
  );
  assert.equal(
    islandAriaLabel({ page: 'weather', pages: PAGES, say: '18 degrees, cloudy', alert: null }),
    'Weather, 2 of 2: 18 degrees, cloudy. Opens the island hub.'
  );
  assert.equal(
    islandAriaLabel({ page: 'weather', pages: PAGES, say: '18 degrees, cloudy', alert: 'cpu' }),
    'Weather, 2 of 2: 18 degrees, cloudy. Alert: CPU high. Opens the island hub.'
  );
  assert.match(islandAriaLabel({ page: 'media', pages: PAGES, say: 'x', alert: 'memory' }), /Alert: memory high\. Opens/);
  assert.match(islandAriaLabel({ page: 'media', pages: PAGES, say: 'x', alert: 'both' }), /Alert: CPU and memory high\. Opens/);
});

test('islandAriaLabel never holds a percentage, NaN, undefined or null', () => {
  for (const alert of [null, 'cpu', 'memory', 'both']) {
    const label = islandAriaLabel({ page: 'weather', pages: PAGES, say: islandGlanceSay('weather', ctx()), alert });
    assert.doesNotMatch(label, /\d+\s*%|NaN|undefined|null/);
  }
});

test('restingPage: a shared Media page while idle shows Weather; everything else is unchanged', () => {
  assert.equal(restingPage('media', true), 'weather');
  assert.equal(restingPage('media', false), 'media');
  assert.equal(restingPage('weather', true), 'weather');
  assert.equal(restingPage('weather', false), 'weather');
});

test('ringPercentText is unchanged (the panel rings keep their percentages)', () => {
  assert.equal(ringPercentText(23), '23%');
  assert.equal(ringPercentText(140), '100%');
  assert.equal(ringPercentText(null), '—');
});
