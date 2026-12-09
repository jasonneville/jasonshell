// PRD-33 media now-playing: pure renderer helpers (RED until src/features/top-bar/media.ts exists).
//
// Required API (src/features/top-bar/media.ts):
//   parseMediaSnapshot(unknown): { session: MediaSession | null } | null   (strict; null on any malformed payload)
//   mediaLabel(session): string        "Title — Artist" | "Title" | app name
//   mediaAriaLabel(session): string    "Now playing: Title by Artist in App"
//   playPauseLabel(status): 'Pause' | 'Play'
// D1 additions to MediaSession (parse back-compat: payloads without them still parse, defaulting to the empties):
//   appIconUrl: string   sanitizeIconUrl(...)  -> '' when missing / not an icon-protocol URL
//   artUrl: string       sanitizeIconUrl(...)  -> '' when missing / not an icon-protocol URL
//   artPalette: { dominant: string, secondary: string } | null   kept only when BOTH match /^#[0-9a-f]{6}$/i (normalised lowercase)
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
  appIconUrl: '',
  artUrl: '',
  artPalette: null,
  positionMs: null,
  durationMs: null,
  positionUpdatedAtMs: null,
  canSeek: false,
  isLive: false,
  volume: null,
  ...over
});
const ICON = `http://icon.localhost/${'a'.repeat(32)}`;
const ART = `http://icon.localhost/${'0123456789abcdef'.repeat(2)}`;
// What Rust sent before D1: no icon / art fields at all.
const legacy = (over = {}) => {
  const { appIconUrl, artUrl, artPalette, positionMs, durationMs, positionUpdatedAtMs, canSeek, isLive, volume, ...rest } = session(over);
  return rest;
};
const TIMED = { positionMs: 60000, durationMs: 210000, positionUpdatedAtMs: 1700000000000, canSeek: true };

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

test('parseMediaSnapshot keeps valid icon and art URLs and a valid palette', () => {
  const palette = { dominant: '#aa3322', secondary: '#11080a' };
  const out = parseMediaSnapshot({ session: session({ appIconUrl: ICON, artUrl: ART, artPalette: palette }) });
  assert.equal(out.session.appIconUrl, ICON);
  assert.equal(out.session.artUrl, ART);
  assert.deepEqual(out.session.artPalette, palette);
  const off = parseMediaSnapshot({ session: session({ appIconUrl: `icon://localhost/${'b'.repeat(32)}` }) });
  assert.equal(off.session.appIconUrl, `icon://localhost/${'b'.repeat(32)}`, 'the non-Windows icon scheme is also valid');
});

test('parseMediaSnapshot still accepts the pre-D1 wire shape and defaults the new fields', () => {
  const out = parseMediaSnapshot({ session: legacy() });
  assert.notEqual(out, null);
  assert.equal(out.session.appIconUrl, '');
  assert.equal(out.session.artUrl, '');
  assert.equal(out.session.artPalette, null);
  assert.equal(out.session.title, 'Song');
  assert.equal(parseMediaSnapshot({ session: legacy({ album: null }) }).session.album, null);
});

test('parseMediaSnapshot drops invalid or hostile icon and art URLs to the empty string without rejecting the session', () => {
  const bad = [
    'https://example.com/a.png', 'http://icon.localhost/short', `http://icon.localhost/${'A'.repeat(32)}`,
    `http://icon.localhost/${'a'.repeat(33)}`, `http://icon.localhost/${'a'.repeat(32)}?x=1`, `http://icon.localhost/${'a'.repeat(32)}/extra`,
    `http://icon.localhost.evil.test/${'a'.repeat(32)}`, `data:image/png;base64,${'A'.repeat(40)}`, 'javascript:alert(1)',
    `file:///C:/${'a'.repeat(32)}`, '', '   ', 5, null, undefined, {}, [], true
  ];
  for (const value of bad) {
    for (const field of ['appIconUrl', 'artUrl']) {
      const out = parseMediaSnapshot({ session: session({ [field]: value }) });
      assert.notEqual(out, null, `${field}=${JSON.stringify(value)} must not reject the whole snapshot`);
      assert.equal(out.session[field], '', `${field}=${JSON.stringify(value)}`);
      assert.equal(out.session.title, 'Song');
    }
  }
});

test('parseMediaSnapshot normalises a valid palette to lowercase hex', () => {
  const out = parseMediaSnapshot({ session: session({ artPalette: { dominant: '#AABBCC', secondary: '#0A0b0C' } }) });
  assert.deepEqual(out.session.artPalette, { dominant: '#aabbcc', secondary: '#0a0b0c' });
});

test('parseMediaSnapshot keeps the palette only when BOTH colours are #rrggbb, else null', () => {
  const ok = '#123456';
  const bad = [
    { dominant: ok }, { secondary: ok }, {}, { dominant: ok, secondary: '#12345' }, { dominant: ok, secondary: '#1234567' },
    { dominant: ok, secondary: '123456' }, { dominant: ok, secondary: '#12345g' }, { dominant: ok, secondary: 'red' },
    { dominant: ok, secondary: 'rgb(0,0,0)' }, { dominant: ok, secondary: '#123456 ' }, { dominant: ok, secondary: '#123456;x' },
    { dominant: ok, secondary: 5 }, { dominant: null, secondary: ok }, { dominant: ok, secondary: null }, { dominant: '', secondary: '' },
    null, 'x', 5, [], [ok, ok], undefined
  ];
  for (const artPalette of bad) {
    const out = parseMediaSnapshot({ session: session({ artPalette }) });
    assert.notEqual(out, null, `palette ${JSON.stringify(artPalette)} must not reject the snapshot`);
    assert.equal(out.session.artPalette, null, JSON.stringify(artPalette));
  }
});

test('parseMediaSnapshot palette does not alias the input and ignores extra palette keys', () => {
  const input = { session: session({ artPalette: { dominant: '#aabbcc', secondary: '#112233', extra: 'x' } }) };
  const out = parseMediaSnapshot(input);
  assert.deepEqual(out.session.artPalette, { dominant: '#aabbcc', secondary: '#112233' });
  out.session.artPalette.dominant = '#000000';
  assert.equal(input.session.artPalette.dominant, '#aabbcc');
});

test('the new fields do not change the labels', () => {
  const rich = session({ appIconUrl: ICON, artUrl: ART, artPalette: { dominant: '#aabbcc', secondary: '#112233' } });
  assert.equal(mediaLabel(rich), 'Song — Artist');
  assert.equal(mediaAriaLabel(rich), 'Now playing: Song by Artist in Spotify');
});

test('parseMediaSnapshot keeps a valid timeline and volume', () => {
  const volume = { percent: 42, muted: true };
  const out = parseMediaSnapshot({ session: session({ ...TIMED, volume }) });
  assert.deepEqual({ ...out.session }, { ...session({ ...TIMED, volume }) });
});

test('the timeline and volume fields default to null/false when missing (older payloads)', () => {
  const out = parseMediaSnapshot({ session: legacy() });
  assert.notEqual(out, null);
  assert.deepEqual(
    [out.session.positionMs, out.session.durationMs, out.session.positionUpdatedAtMs, out.session.canSeek, out.session.volume],
    [null, null, null, false, null]
  );
});

test('invalid timeline fields degrade to null without rejecting the session', () => {
  const bad = ['x', -1, NaN, Infinity, null, undefined, {}, [], true];
  for (const field of ['positionMs', 'durationMs', 'positionUpdatedAtMs']) {
    for (const value of bad) {
      const out = parseMediaSnapshot({ session: session({ ...TIMED, [field]: value }) });
      assert.notEqual(out, null, `${field}=${String(value)}`);
      assert.equal(out.session[field], null, `${field}=${String(value)}`);
      assert.equal(out.session.title, 'Song');
    }
  }
  for (const value of ['yes', 1, 0, null, undefined, {}]) {
    const out = parseMediaSnapshot({ session: session({ ...TIMED, canSeek: value }) });
    assert.equal(out.session.canSeek, false, String(value));
  }
});

test('without a duration there is no position and no seeking; position never exceeds the duration', () => {
  const none = parseMediaSnapshot({ session: session({ ...TIMED, durationMs: null }) }).session;
  assert.deepEqual([none.positionMs, none.positionUpdatedAtMs, none.canSeek], [null, null, false]);
  const late = parseMediaSnapshot({ session: session({ ...TIMED, positionMs: 999999 }) }).session;
  assert.equal(late.positionMs, 210000);
});

test('invalid volume degrades to null; a valid percent is rounded and clamped to 0..100', () => {
  const bad = [
    null, undefined, 5, 'x', [], {}, { percent: 50 }, { muted: false }, { percent: '50', muted: false },
    { percent: 50, muted: 'no' }, { percent: NaN, muted: false }, { percent: Infinity, muted: false }, { percent: null, muted: false }
  ];
  for (const volume of bad) {
    const out = parseMediaSnapshot({ session: session({ volume }) });
    assert.notEqual(out, null, JSON.stringify(volume));
    assert.equal(out.session.volume, null, JSON.stringify(volume));
  }
  const v = (percent) => parseMediaSnapshot({ session: session({ volume: { percent, muted: false } }) }).session.volume.percent;
  assert.deepEqual([v(33.6), v(-4), v(250), v(0), v(100)], [34, 0, 100, 0, 100]);
});

test('the volume does not alias the input', () => {
  const input = { session: session({ volume: { percent: 10, muted: false } }) };
  const out = parseMediaSnapshot(input);
  out.session.volume.percent = 99;
  assert.equal(input.session.volume.percent, 10);
});

test('isLive is true only for an explicit true with no duration; everything else is false without rejecting', () => {
  const live = parseMediaSnapshot({ session: session({ isLive: true, positionMs: 5000 }) }).session;
  assert.equal(live.isLive, true);
  assert.equal(live.durationMs, null);
  for (const value of ['true', 1, 0, null, undefined, {}, [], 'yes']) {
    const out = parseMediaSnapshot({ session: session({ isLive: value }) });
    assert.notEqual(out, null, String(value));
    assert.equal(out.session.isLive, false, String(value));
  }
  assert.equal(parseMediaSnapshot({ session: legacy() }).session.isLive, false, 'missing defaults to false');
  const contradictory = parseMediaSnapshot({ session: session({ ...TIMED, isLive: true }) }).session;
  assert.equal(contradictory.isLive, false, 'a known duration is never live');
});
