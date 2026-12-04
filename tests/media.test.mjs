// PRD-33 media now-playing: pure renderer helpers (RED until src/features/top-bar/media.ts exists).
//
// Required API (src/features/top-bar/media.ts):
//   parseMediaSnapshot(unknown): { session: MediaSession | null } | null   (strict; null on any malformed payload)
//   mediaLabel(session): string        "Title — Artist" | "Title" | app name
//   mediaAriaLabel(session): string    "Now playing: Title by Artist in App"
//   playPauseLabel(status): 'Pause' | 'Play'
import assert from 'node:assert/strict';
import test from 'node:test';
import { mediaAriaLabel, mediaLabel, parseMediaSnapshot, playPauseLabel } from '../dist-tests/features/top-bar/media.js';

const session = (over = {}) => ({
  appName: 'Spotify',
  title: 'Song',
  artist: 'Artist',
  album: 'Album',
  status: 'playing',
  canPlayPause: true,
  canNext: true,
  canPrevious: true,
  ...over
});

test('parseMediaSnapshot accepts the Rust wire shape, including a null session and a null album', () => {
  assert.deepEqual(parseMediaSnapshot({ session: session() }), { session: session() });
  assert.deepEqual(parseMediaSnapshot({ session: null }), { session: null });
  assert.deepEqual(parseMediaSnapshot({ session: session({ album: null }) }), { session: session({ album: null }) });
});

test('parseMediaSnapshot accepts every status Rust can send', () => {
  for (const status of ['playing', 'paused', 'stopped', 'changing', 'closed', 'opened', 'unknown']) {
    assert.equal(parseMediaSnapshot({ session: session({ status }) })?.session?.status, status);
  }
});

test('parseMediaSnapshot rejects malformed payloads as null instead of throwing or rendering garbage', () => {
  const bad = [
    undefined, null, 0, 'x', [], {}, { session: undefined }, { session: 5 }, { session: [] }, { session: 'x' },
    { session: session({ status: 'buffering' }) },
    { session: session({ status: 4 }) },
    { session: session({ status: undefined }) },
    { session: session({ title: 5 }) },
    { session: session({ title: null }) },
    { session: session({ artist: undefined }) },
    { session: session({ appName: {} }) },
    { session: session({ album: 5 }) },
    { session: session({ canPlayPause: 'yes' }) },
    { session: session({ canNext: 1 }) },
    { session: session({ canPrevious: null }) }
  ];
  for (const value of bad) assert.equal(parseMediaSnapshot(value), null, JSON.stringify(value));
});

test('parseMediaSnapshot does not alias or mutate its input', () => {
  const input = { session: session() };
  const frozen = structuredClone(input);
  const out = parseMediaSnapshot(input);
  assert.deepEqual(input, frozen);
  out.session.title = 'changed';
  assert.equal(input.session.title, 'Song');
});

test('mediaLabel is "Title — Artist" and falls back to the title, then the app name', () => {
  assert.equal(mediaLabel(session()), 'Song — Artist');
  assert.equal(mediaLabel(session({ artist: '' })), 'Song');
  assert.equal(mediaLabel(session({ artist: '   ' })), 'Song');
  assert.equal(mediaLabel(session({ title: '', artist: '' })), 'Spotify');
  assert.equal(mediaLabel(session({ title: '  ', artist: '' })), 'Spotify');
});

test('mediaAriaLabel names the track, the artist and the app', () => {
  assert.equal(mediaAriaLabel(session()), 'Now playing: Song by Artist in Spotify');
  assert.equal(mediaAriaLabel(session({ artist: '' })), 'Now playing: Song in Spotify');
  assert.match(mediaAriaLabel(session({ title: '', artist: '' })), /^Now playing: .*Spotify/);
});

test('playPauseLabel is Pause only while playing', () => {
  assert.equal(playPauseLabel('playing'), 'Pause');
  for (const status of ['paused', 'stopped', 'changing', 'closed', 'opened', 'unknown']) {
    assert.equal(playPauseLabel(status), 'Play', status);
  }
});
