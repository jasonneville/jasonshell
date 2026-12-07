// D1 duotone island panel: pure colour maths (RED until src/features/island/duotone.ts exists).
//
// Required API (src/features/island/duotone.ts; no DOM):
//   relativeLuminance(hex): number                 WCAG 2.x sRGB relative luminance, 0..1
//   contrastRatio(a, b): number                    (L1 + .05) / (L2 + .05), lighter first, symmetric
//   clampLuminance(hex, target): string            scale RGB toward black until L <= target; colours already <= target unchanged
//   liftLuminance(hex, target): string             mix toward white until L >= target (decorative accent); brighter colours unchanged
//   duotonePalette(palette | null, appName): { lo, hi, accent, source: 'art' | 'app' }
//       lo = clampLuminance(secondary, 0.008); hi = clampLuminance(dominant, <= 0.12); accent = liftLuminance(dominant, 0.45)
//       null palette -> hue seeded deterministically from a hash of appName, source 'app'.
//   GUARANTEE: for ANY input pair, white text has contrastRatio >= 6.3 on both `hi` and `lo`.
//
// CONTRACT NOTE (flagged to the leader): WCAG gives white-on-L=0.12 as 1.05 / 0.17 = 6.18:1, not 6.3:1. The mockup's
// "L <= 0.12 => 6.3:1" claim is arithmetically wrong. 6.3:1 needs L <= 0.1166. This file pins the stated >= 6.3
// guarantee; the implementation must clamp `hi` at L <= ~0.115 (still satisfying "hi L <= 0.12").
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  clampLuminance,
  contrastRatio,
  duotonePalette,
  liftLuminance,
  relativeLuminance
} from '../dist-tests/features/island/duotone.js';

const HEX = /^#[0-9a-f]{6}$/;
const near = (actual, expected, epsilon = 0.002) => assert.ok(Math.abs(actual - expected) <= epsilon, `${actual} vs ${expected}`);
const channels = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const toHex = (r, g, b) => `#${[r, g, b].map((v) => v.toString(16).padStart(2, '0')).join('')}`;

// Deterministic PRNG so the "randomised" guarantee test is reproducible in CI (mulberry32).
const prng = (seed) => () => {
  seed = (seed + 0x6d2b79f5) | 0;
  let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
  t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};

test('relativeLuminance follows the WCAG sRGB formula', () => {
  assert.equal(relativeLuminance('#000000'), 0);
  near(relativeLuminance('#ffffff'), 1, 1e-9);
  near(relativeLuminance('#ff0000'), 0.2126, 1e-4);
  near(relativeLuminance('#00ff00'), 0.7152, 1e-4);
  near(relativeLuminance('#0000ff'), 0.0722, 1e-4);
  near(relativeLuminance('#808080'), 0.2159, 1e-3);
  near(relativeLuminance('#FF0000'), 0.2126, 1e-4);
});

test('contrastRatio is symmetric, 21 for black on white and 1 for equal colours', () => {
  near(contrastRatio('#ffffff', '#000000'), 21, 1e-6);
  near(contrastRatio('#000000', '#ffffff'), 21, 1e-6);
  near(contrastRatio('#336699', '#336699'), 1, 1e-9);
  assert.equal(contrastRatio('#123456', '#fedcba'), contrastRatio('#fedcba', '#123456'));
  near(contrastRatio('#ffffff', '#777777'), 4.48, 0.02);
});

test('clampLuminance leaves colours at or below the target exactly as they are', () => {
  assert.equal(clampLuminance('#000000', 0.12), '#000000');
  assert.equal(clampLuminance('#101010', 0.12), '#101010');
  assert.ok(relativeLuminance('#0a0b0c') <= 0.008);
  assert.equal(clampLuminance('#0a0b0c', 0.008), '#0a0b0c');
});

test('clampLuminance scales bright colours toward black without leaving the hue or collapsing to black', () => {
  for (const [input, target] of [['#ffffff', 0.12], ['#ff8000', 0.12], ['#e8d9c0', 0.12], ['#00ff00', 0.008], ['#ffff00', 0.115]]) {
    const out = clampLuminance(input, target);
    assert.match(out, HEX, `${input} -> ${out} is lowercase #rrggbb`);
    assert.ok(relativeLuminance(out) <= target + 1e-9, `${input} -> ${out} L ${relativeLuminance(out)} <= ${target}`);
    assert.ok(relativeLuminance(out) >= target * 0.6, `${input} -> ${out} is not clamped far below the target`);
    const [r, g, b] = channels(input);
    const [cr, cg, cb] = channels(out);
    assert.ok(cr <= r && cg <= g && cb <= b, `${out} only darkens ${input}`);
  }
  // Hue ratio preserved (scaling, not desaturating): orange keeps red > green > blue.
  const [r, g, b] = channels(clampLuminance('#ff8000', 0.12));
  assert.ok(r > g && g > b);
});

test('liftLuminance mixes toward white until the target, never darkens, and leaves bright colours alone', () => {
  for (const input of ['#000000', '#102030', '#661111', '#223344']) {
    const out = liftLuminance(input, 0.45);
    assert.match(out, HEX);
    assert.ok(relativeLuminance(out) >= 0.45 - 0.01, `${input} -> ${out} L ${relativeLuminance(out)} >= .45`);
    const [r, g, b] = channels(input);
    const [lr, lg, lb] = channels(out);
    assert.ok(lr >= r && lg >= g && lb >= b, `${out} only lightens ${input}`);
  }
  assert.equal(liftLuminance('#ffffff', 0.45), '#ffffff');
  assert.equal(liftLuminance('#f0e0d0', 0.45), '#f0e0d0');
});

test('duotonePalette with art colours: source art, lowercase hex, lo/hi inside their luminance bounds, accent lifted', () => {
  const out = duotonePalette({ dominant: '#e8553a', secondary: '#1a3c8f' }, 'Spotify');
  assert.equal(out.source, 'art');
  for (const key of ['lo', 'hi', 'accent']) assert.match(out[key], HEX, key);
  assert.ok(relativeLuminance(out.lo) <= 0.008 + 1e-9, `lo ${out.lo}`);
  assert.ok(relativeLuminance(out.hi) <= 0.12 + 1e-9, `hi ${out.hi}`);
  assert.ok(relativeLuminance(out.accent) >= 0.45 - 0.01, `accent ${out.accent}`);
  assert.ok(relativeLuminance(out.hi) > relativeLuminance(out.lo), 'hi is the highlight, lo the shadow');
});

test('duotonePalette derives lo from secondary and hi/accent from dominant, not the other way round', () => {
  const swapped = duotonePalette({ dominant: '#1a3c8f', secondary: '#e8553a' }, 'Spotify');
  const normal = duotonePalette({ dominant: '#e8553a', secondary: '#1a3c8f' }, 'Spotify');
  assert.notEqual(swapped.hi, normal.hi);
  assert.notEqual(swapped.lo, normal.lo);
  assert.equal(duotonePalette({ dominant: '#e8553a', secondary: '#1a3c8f' }, 'Other').hi, normal.hi, 'app name is ignored when art colours exist');
});

test('duotonePalette without a palette is seeded by the app name: source app, deterministic, differs between apps', () => {
  const a = duotonePalette(null, 'Spotify');
  assert.equal(a.source, 'app');
  assert.deepEqual(duotonePalette(null, 'Spotify'), a, 'same app -> same palette');
  for (const key of ['lo', 'hi', 'accent']) assert.match(a[key], HEX, key);
  const names = ['Spotify', 'Chrome', 'VLC', 'Groove Music', 'Apple Music', 'YouTube'];
  const seen = new Set(names.map((name) => duotonePalette(null, name).hi));
  assert.ok(seen.size >= 4, `app names should spread over hues, got ${seen.size} distinct of ${names.length}`);
});

test('duotonePalette survives empty, huge and hostile app names without throwing', () => {
  for (const name of ['', ' ', 'x'.repeat(10_000), '<img src=x onerror=1>', '\u{1F3B5}', '\u0000']) {
    const out = duotonePalette(null, name);
    assert.equal(out.source, 'app');
    for (const key of ['lo', 'hi', 'accent']) assert.match(out[key], HEX, `${JSON.stringify(name).slice(0, 20)} ${key}`);
    assert.ok(contrastRatio('#ffffff', out.hi) >= 6.3);
  }
});

const guarantee = (palette, label) => {
  const out = duotonePalette(palette, label);
  const hi = contrastRatio('#ffffff', out.hi);
  const lo = contrastRatio('#ffffff', out.lo);
  assert.ok(hi >= 6.3, `white on hi ${out.hi} (from ${JSON.stringify(palette)}) = ${hi.toFixed(3)} < 6.3`);
  assert.ok(lo >= 6.3, `white on lo ${out.lo} (from ${JSON.stringify(palette)}) = ${lo.toFixed(3)} < 6.3`);
};

test('GUARANTEE: white text keeps >= 6.3:1 on hi and lo for the extreme and stress colours', () => {
  const stress = ['#ffffff', '#000000', '#ff0000', '#00ff00', '#0000ff', '#ffff00', '#00ffff', '#ff00ff', '#fefefe', '#f5f5f5',
    '#e8e8e8', '#808080', '#ffe08a', '#7fff00', '#FFFFFF', '#FfFf00'];
  for (const a of stress) for (const b of stress) guarantee({ dominant: a, secondary: b }, 'x');
});

test('GUARANTEE: 3000 seeded-random colour pairs and app names all keep >= 6.3:1 on hi and lo', () => {
  const next = prng(0xd1d1d1);
  const colour = () => toHex(Math.floor(next() * 256), Math.floor(next() * 256), Math.floor(next() * 256));
  for (let i = 0; i < 3000; i++) guarantee({ dominant: colour(), secondary: colour() }, 'x');
  for (let i = 0; i < 300; i++) guarantee(null, `app-${Math.floor(next() * 1e9).toString(36)}`);
  // Biased draws that sit right at the clamp boundary: very bright, near-white and saturated primaries.
  for (let i = 0; i < 1000; i++) {
    const bright = () => toHex(200 + Math.floor(next() * 56), 200 + Math.floor(next() * 56), 200 + Math.floor(next() * 56));
    const primary = () => toHex(next() < 0.5 ? 255 : 0, next() < 0.5 ? 255 : Math.floor(next() * 256), next() < 0.5 ? 0 : 255);
    guarantee({ dominant: bright(), secondary: primary() }, 'x');
  }
});
