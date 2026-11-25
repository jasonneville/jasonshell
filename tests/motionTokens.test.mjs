// Tier 3 item 6 (M): spring easings are derived from a documented spring, not hand-typed. RED until
// scripts/generate-motion-tokens.mjs exists. The oracle below is the closed-form step response, written
// independently of the generator, so the generator is checked against physics rather than against itself.
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import postcss from 'postcss';
import { SPRINGS, checkMotionTokens, renderMotionBlock, sampleSpring, toLinear } from '../scripts/generate-motion-tokens.mjs';

const root = fileURLToPath(new URL('../', import.meta.url));
const tokensCss = readFileSync(join(root, 'src/ui/tokens.css'), 'utf8');

function oracle({ stiffness: k, damping: c, mass: m = 1 }, t) {
  const wn = Math.sqrt(k / m);
  const zeta = c / (2 * Math.sqrt(k * m));
  if (zeta >= 1 - 1e-9) return 1 - Math.exp(-wn * t) * (1 + wn * t);
  const wd = wn * Math.sqrt(1 - zeta * zeta);
  return 1 - Math.exp(-zeta * wn * t) * (Math.cos(wd * t) + ((zeta * wn) / wd) * Math.sin(wd * t));
}
const zetaOf = ({ stiffness: k, damping: c, mass: m = 1 }) => c / (2 * Math.sqrt(k * m));
const overshootOf = (spec) => {
  const zeta = zetaOf(spec);
  return zeta >= 1 ? 0 : Math.exp((-Math.PI * zeta) / Math.sqrt(1 - zeta * zeta));
};
function settlingSeconds(spec) {
  let last = 0;
  for (let t = 0; t < 3; t += 0.0005) if (Math.abs(1 - oracle(spec, t)) > 0.005) last = t;
  return last;
}

test('the spring set is documented: enter overshoots slightly, settle never does', () => {
  assert.deepEqual(Object.keys(SPRINGS).sort(), ['enter', 'settle']);
  const enter = zetaOf(SPRINGS.enter);
  assert.ok(enter > 0.6 && enter < 0.95, `enter damping ratio ${enter}`);
  assert.ok(overshootOf(SPRINGS.enter) > 0.005 && overshootOf(SPRINGS.enter) < 0.05);
  assert.ok(zetaOf(SPRINGS.settle) >= 1);
});

for (const name of ['enter', 'settle']) {
  test(`${name}: sampled points follow the closed-form response`, () => {
    const spec = SPRINGS[name];
    const { points, durationMs, overshoot } = sampleSpring(spec);
    assert.ok(points.length >= 16 && points.length <= 48, `${points.length} points`);
    assert.equal(points[0], 0);
    assert.equal(points.at(-1), 1);
    for (const point of points) assert.equal(point, Math.round(point * 1e4) / 1e4, 'four decimals');
    const seconds = durationMs / 1000;
    points.forEach((point, index) => {
      const expected = oracle(spec, (index / (points.length - 1)) * seconds);
      assert.ok(Math.abs(point - expected) < (index === points.length - 1 ? 0.006 : 0.003), `point ${index}: ${point} vs ${expected}`);
    });
    assert.ok(Math.abs(overshoot - overshootOf(spec)) < 0.004, `overshoot ${overshoot} vs ${overshootOf(spec)}`);
    assert.ok(Math.max(...points) <= 1 + overshootOf(spec) + 0.004);
    if (name === 'settle') assert.ok(Math.max(...points) <= 1, 'critically damped never overshoots');
  });

  test(`${name}: duration is the 0.5% settling time and is product-sane`, () => {
    const { durationMs } = sampleSpring(SPRINGS[name]);
    const expected = settlingSeconds(SPRINGS[name]) * 1000;
    assert.ok(Math.abs(durationMs - expected) / expected < 0.06, `${durationMs} vs ${expected}`);
    assert.ok(durationMs >= 160 && durationMs <= 420, `${durationMs}ms`);
  });
}

test('sampling is deterministic', () => {
  assert.deepEqual(sampleSpring(SPRINGS.enter), sampleSpring(SPRINGS.enter));
});

test('toLinear renders a valid linear() easing', () => {
  assert.equal(toLinear([0, 0.5, 1]), 'linear(0, 0.5, 1)');
  const text = toLinear(sampleSpring(SPRINGS.enter).points);
  assert.ok(text.startsWith('linear(0, ') && text.endsWith(', 1)'));
  const stops = text.slice('linear('.length, -1).split(', ').map(Number);
  assert.ok(stops.every(Number.isFinite));
});

function rootDeclarations(css, wrap = (rule) => rule) {
  const found = new Map();
  postcss.parse(css).walkRules((rule) => {
    if (!wrap(rule) || !rule.selectors.includes(':root')) return;
    rule.walkDecls((decl) => found.set(decl.prop, decl.value));
  });
  return found;
}

test('tokens.css exposes generated spring tokens equal to the generator output', () => {
  const plain = rootDeclarations(tokensCss, (rule) => rule.parent.type === 'root');
  for (const name of ['enter', 'settle']) {
    const { points, durationMs } = sampleSpring(SPRINGS[name]);
    assert.equal(plain.get(`--js-ease-spring-${name}`), toLinear(points));
    assert.equal(plain.get(`--js-duration-spring-${name}`), `${Math.round(durationMs / 10) * 10}ms`);
  }
  assert.equal(plain.get('--js-duration-exit'), '140ms');
  assert.ok(plain.has('--js-ease-exit'));
});

test('tokens.css has a cubic-bezier fallback for engines without linear()', () => {
  let fallback;
  postcss.parse(tokensCss).walkAtRules('supports', (atRule) => { if (/not/.test(atRule.params) && /linear\(/.test(atRule.params)) fallback = atRule; });
  assert.ok(fallback, '@supports not (... linear(...)) block');
  const values = rootDeclarations(fallback.toString());
  for (const name of ['enter', 'settle']) assert.match(values.get(`--js-ease-spring-${name}`) ?? '', /^cubic-bezier\(/);
});

test('reduced motion collapses the spring and exit durations', () => {
  let collapsed = new Map();
  postcss.parse(tokensCss).walkAtRules('media', (atRule) => {
    if (/prefers-reduced-motion/.test(atRule.params)) collapsed = rootDeclarations(atRule.toString());
  });
  for (const token of ['--js-duration-spring-enter', '--js-duration-spring-settle', '--js-duration-exit']) assert.equal(collapsed.get(token), '1ms', token);
});

test('checkMotionTokens accepts the committed tokens and rejects drift', () => {
  assert.deepEqual(checkMotionTokens(tokensCss), []);
  assert.ok(checkMotionTokens(tokensCss.replace(/(--js-ease-spring-enter:\s*linear\(0, )[\d.]+/, '$10.9999')).length > 0, 'tampered point');
  assert.ok(checkMotionTokens(tokensCss.replace('--js-ease-spring-settle', '--js-ease-spring-gone')).length > 0, 'missing token');
  assert.ok(renderMotionBlock().includes('@supports not'), 'generator owns the fallback');
});

// Regression guard (green today): motion animates only opacity and transform.
const LAYOUT = /^(width|height|min-|max-|top|left|right|bottom|inset|margin|padding|gap|flex|font-size|line-height|border-width|grid)/;
function cssFiles(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => (entry.isDirectory() ? cssFiles(join(dir, entry.name)) : entry.name.endsWith('.css') ? [join(dir, entry.name)] : []));
}

test('no stylesheet animates a layout property or uses transition: all', () => {
  const offenders = [];
  for (const file of cssFiles(join(root, 'src'))) {
    postcss.parse(readFileSync(file, 'utf8')).walkDecls((decl) => {
      if (decl.parent?.type === 'rule' && decl.parent.parent?.type === 'atrule' && decl.parent.parent.name === 'keyframes' && LAYOUT.test(decl.prop)) offenders.push(`${file}: keyframe ${decl.prop}`);
      if (decl.parent?.type === 'atrule' && decl.parent.name === 'keyframes') return;
      if (decl.parent?.parent?.type === 'atrule' && decl.parent.parent.name === 'keyframes') return;
      if (decl.prop === 'transition-property' || decl.prop === 'transition') {
        for (const part of decl.value.split(',')) {
          const property = part.trim().split(/\s+/)[0];
          if (property === 'all' || LAYOUT.test(property)) offenders.push(`${file}: ${decl.prop} ${property}`);
        }
      }
    });
  }
  assert.deepEqual(offenders, []);
});
