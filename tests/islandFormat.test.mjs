// Island pill pure formatters (RED until src/features/island/island.ts exists).
//
// Required API (src/features/island/island.ts; no DOM, no feed access):
//   ISLAND_ALERT_THRESHOLD = 85
//   islandPillState(session: MediaSession | null): 'idle' | 'playing' | 'paused'
//       null session -> 'idle'; status 'playing' -> 'playing'; every other status (paused, stopped, changing, ...) -> 'paused'.
//   islandAlert(cpuPercent: number | null, memoryPercent: number | null): 'cpu' | 'memory' | 'both' | null
//       a value counts when it is a finite number >= 85; null / NaN never alert.
//   islandAriaLabel(session: MediaSession | null, cpuPercent: number | null, memoryPercent: number | null): string
//       "Now playing: <Title> by <Artist>. CPU 23%, memory 41%" | "Nothing playing. CPU 23%, memory 41%"
//       (title/artist drop out when blank; falls back to the app name; an unavailable metric drops out of the sentence
//       and the label never contains NaN / undefined / null).
//   ringPercentText(value: number | null): string   whole percent "23%" (rounded, clamped 0..100) or "—" when unavailable.
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  ISLAND_ALERT_THRESHOLD,
  islandAlert,
  islandAriaLabel,
  islandPillState,
  ringPercentText
} from '../dist-tests/features/island/island.js';

const session = (over = {}) => ({
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
  canPlayPause: true, canNext: true, canPrevious: true, ...over
});

test('the alert threshold is 85 percent', () => {
  assert.equal(ISLAND_ALERT_THRESHOLD, 85);
});

test('islandPillState maps the session to idle / playing / paused', () => {
  assert.equal(islandPillState(null), 'idle');
  assert.equal(islandPillState(session()), 'playing');
  for (const status of ['paused', 'stopped', 'changing', 'closed', 'opened', 'unknown']) {
    assert.equal(islandPillState(session({ status })), 'paused', status);
  }
});

test('islandAlert fires at exactly 85 and not at 84, per metric and for both', () => {
  assert.equal(islandAlert(84, 84), null);
  assert.equal(islandAlert(85, 84), 'cpu');
  assert.equal(islandAlert(84, 85), 'memory');
  assert.equal(islandAlert(85, 85), 'both');
  assert.equal(islandAlert(100, 100), 'both');
  assert.equal(islandAlert(0, 0), null);
});

test('islandAlert ignores unavailable and non-finite values', () => {
  assert.equal(islandAlert(null, null), null);
  assert.equal(islandAlert(null, 90), 'memory');
  assert.equal(islandAlert(90, null), 'cpu');
  assert.equal(islandAlert(Number.NaN, Number.NaN), null);
  assert.equal(islandAlert(Number.POSITIVE_INFINITY, 10), 'cpu');
});

test('islandAriaLabel names the track and both metrics', () => {
  assert.equal(islandAriaLabel(session(), 23, 41), 'Now playing: Song by Artist. CPU 23%, memory 41%');
  assert.equal(islandAriaLabel(null, 23, 41), 'Nothing playing. CPU 23%, memory 41%');
});

test('islandAriaLabel falls back to the title alone, then the app name', () => {
  assert.match(islandAriaLabel(session({ artist: '' }), 1, 2), /^Now playing: Song\. /);
  assert.doesNotMatch(islandAriaLabel(session({ artist: '' }), 1, 2), /by/);
  assert.match(islandAriaLabel(session({ title: '', artist: '' }), 1, 2), /^Now playing: Spotify\. /);
});

test('islandAriaLabel drops an unavailable metric and never prints NaN / undefined / null', () => {
  for (const [cpu, mem] of [[null, 41], [23, null], [null, null], [Number.NaN, 5]]) {
    const label = islandAriaLabel(session(), cpu, mem);
    assert.doesNotMatch(label, /NaN|undefined|null/);
    assert.match(label, /^Now playing: Song by Artist/);
  }
  assert.doesNotMatch(islandAriaLabel(session(), null, 41), /CPU/);
  assert.doesNotMatch(islandAriaLabel(session(), 23, null), /memory/i);
});

test('ringPercentText is a whole percent or the unavailable dash', () => {
  assert.equal(ringPercentText(23), '23%');
  assert.equal(ringPercentText(23.6), '24%');
  assert.equal(ringPercentText(0), '0%');
  assert.equal(ringPercentText(100), '100%');
  assert.equal(ringPercentText(140), '100%');
  assert.equal(ringPercentText(-3), '0%');
  assert.equal(ringPercentText(null), '—');
  assert.equal(ringPercentText(Number.NaN), '—');
});
