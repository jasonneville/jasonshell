// Tier 3 item 6 (B): text contrast must hold over worst-case backdrops for every built-in theme and for
// custom themes. RED until src/lib/backdropTint.ts exists. The oracle is independent (tests/support/color.mjs).
// Assumption (contract): the glue syncs DWMWA_USE_IMMERSIVE_DARK_MODE to the theme mode, so the system backdrop
// of a dark theme lies in black..#606060 and of a light theme in #a0a0a0..white (contrast is monotone in the
// background luminance, so the two ends bound every backdrop). If that sync fails the window stays opaque.
// Gated roles are text roles; accent and state borders are decoration drawn over the tint and stay gated on the
// opaque surfaces by themeContrastGate. Pure black/white extremes would force alpha >= 0.97 for every theme.
import assert from 'node:assert/strict';
import test from 'node:test';
import { BUILTIN_THEME_PALETTES } from '../dist-tests/lib/builtinThemePalettes.generated.js';
import { backdropAlphaFloor, backdropAlphaFor } from '../dist-tests/lib/backdropTint.js';
import { createCustomTheme } from '../dist-tests/lib/themePalette.js';
import { SHELL_THEMES } from '../dist-tests/lib/themes.js';
import { composite, contrast, luminance, resolvePaletteColor, surfaces } from './support/color.mjs';

const gray = (value) => ({ r: value, g: value, b: value, a: 1 });
const BACKDROPS = { dark: [gray(0), gray(0x60)], light: [gray(0xa0), gray(255)] };
const SURFACES = ['--js-color-surface', '--js-color-surface-raised'];
const RULES = [
  ['--js-color-text-strong', 4.5, SURFACES],
  ['--js-color-text', 4.5, SURFACES],
  ['--js-color-text-muted', 4.5, SURFACES],
  ['--js-color-text-subtle', 3, SURFACES]
];
const modeOf = (palette) => (luminance(surfaces(palette).surface) < 0.18 ? 'dark' : 'light');

function failuresAt(palette, alpha) {
  const failures = [];
  for (const [index, backdrop] of BACKDROPS[modeOf(palette)].entries()) {
    const backdropName = index === 0 ? 'low end' : 'high end';
    for (const [token, min, surfaces] of RULES) {
      for (const surface of surfaces) {
        const tint = resolvePaletteColor(palette, surface);
        const effective = composite({ ...tint, a: alpha }, backdrop);
        const ratio = contrast(resolvePaletteColor(palette, token), effective);
        if (ratio < min) failures.push(`${token} on ${surface} over ${backdropName}: ${ratio.toFixed(2)} < ${min}`);
      }
    }
  }
  return failures;
}
function oracleFloor(palette) {
  if (failuresAt(palette, 1).length) return null;
  let lo = 0; let hi = 1;
  for (let i = 0; i < 24; i += 1) { const mid = (lo + hi) / 2; if (failuresAt(palette, mid).length) lo = mid; else hi = mid; }
  return hi;
}

const ids = SHELL_THEMES.map((theme) => theme.id);
test('every built-in theme is covered by the backdrop gate', () => assert.equal(ids.length, 34));

for (const id of ids) {
  test(`${id}: the tint alpha holds every text rule over its backdrop range, or the theme stays opaque`, () => {
    const palette = BUILTIN_THEME_PALETTES[id];
    const floor = oracleFloor(palette);
    const alpha = backdropAlphaFor(palette);
    const wanted = Math.max(floor + 0.03, 0.72);
    if (floor === null || wanted > 0.97) return assert.equal(alpha, null, 'near-opaque themes are not backdrop capable');
    assert.equal(typeof alpha, 'number');
    assert.ok(alpha >= wanted - 0.011 && alpha <= 0.97, `alpha ${alpha} for floor ${floor}`);
    assert.deepEqual(failuresAt(palette, alpha), []);
  });
}

test('the floor matches an independent bisection within 0.01 and is never below it', () => {
  for (const id of ['base-dark', 'base-light', ...ids.slice(0, 6)]) {
    const palette = BUILTIN_THEME_PALETTES[id];
    const expected = oracleFloor(palette);
    const floor = backdropAlphaFloor(palette);
    assert.ok(floor >= expected - 1e-9 && floor - expected <= 0.01, `${id}: ${floor} vs ${expected}`);
  }
});

test('an alpha below the floor fails and the floor itself passes', () => {
  const palette = BUILTIN_THEME_PALETTES['base-light'];
  const floor = backdropAlphaFloor(palette);
  assert.deepEqual(failuresAt(palette, Math.min(1, floor)), []);
  if (floor > 0.02) assert.ok(failuresAt(palette, floor - 0.02).length > 0);
});

test('a custom theme that cannot hold contrast over a backdrop is opaque (null), never trusted', () => {
  const base = BUILTIN_THEME_PALETTES['base-dark'];
  const weak = { ...base, '--js-color-text-muted': 'rgba(120, 120, 120, 1)', '--js-color-surface': 'rgba(120, 120, 120, 1)' };
  assert.equal(backdropAlphaFor(weak), null);
});

test('custom themes built from a good palette get a computed alpha, not a stored one', () => {
  const theme = createCustomTheme('base-dark', 'Backdrop probe', 'custom:00000000-0000-4000-8000-000000000001');
  const alpha = backdropAlphaFor(theme.palette);
  assert.equal(typeof alpha, 'number');
  assert.deepEqual(failuresAt(theme.palette, alpha), []);
});
