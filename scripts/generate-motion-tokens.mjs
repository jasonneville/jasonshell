// Spring motion tokens. `npm run motion:generate` rewrites the marked block in src/ui/tokens.css;
// `npm run motion:check` (part of `npm run check`) fails when the block drifts from this file.
//
// Each easing is the step response of a damped spring with mass m, stiffness k and damping c:
//   wn = sqrt(k / m)            natural frequency
//   zeta = c / (2 sqrt(k m))    damping ratio
//   zeta < 1: x(t) = 1 - e^(-zeta wn t) (cos(wd t) + (zeta wn / wd) sin(wd t)), wd = wn sqrt(1 - zeta^2)
//   zeta = 1: x(t) = 1 - e^(-wn t) (1 + wn t)
// The duration is the settling time: the last t where |1 - x| > 0.5%. CSS has no spring() function,
// so the response is sampled uniformly over that duration into a linear() easing.
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

/** `enter` overshoots by about 2.8% (panels, menus); `settle` is critically damped (dialogs). */
export const SPRINGS = Object.freeze({
  enter: Object.freeze({ stiffness: 900, damping: 45, mass: 1 }),
  settle: Object.freeze({ stiffness: 900, damping: 60, mass: 1 })
});

/** Engines without linear(): an ease-out with the same character, and the kit's decelerate curve. */
const FALLBACKS = Object.freeze({
  enter: 'cubic-bezier(0.2, 0.9, 0.3, 1.02)',
  settle: 'cubic-bezier(0, 0, 0, 1)'
});

const SETTLED = 0.005;
const START = '/* motion:generated:start (npm run motion:generate) */';
const END = '/* motion:generated:end */';
const TOKENS = new URL('../src/ui/tokens.css', import.meta.url);

function stepResponse({ stiffness, damping, mass }) {
  const wn = Math.sqrt(stiffness / mass);
  const zeta = damping / (2 * Math.sqrt(stiffness * mass));
  if (zeta > 1 + 1e-9) throw new Error(`Overdamped spring (zeta ${zeta}) has no documented response`);
  if (zeta >= 1 - 1e-9) return { zeta: 1, at: (t) => 1 - Math.exp(-wn * t) * (1 + wn * t) };
  const wd = wn * Math.sqrt(1 - zeta * zeta);
  return {
    zeta,
    at: (t) => 1 - Math.exp(-zeta * wn * t) * (Math.cos(wd * t) + ((zeta * wn) / wd) * Math.sin(wd * t))
  };
}

function settlingMs(at) {
  let last = 0;
  for (let ms = 0; ms <= 3000; ms += 0.25) if (Math.abs(1 - at(ms / 1000)) > SETTLED) last = ms;
  return Math.round(last);
}

/** `steps` uniform intervals over the settling time; the last point is pinned to exactly 1. */
export function sampleSpring(spec, steps = 32) {
  const { zeta, at } = stepResponse(spec);
  const durationMs = settlingMs(at);
  const points = Array.from({ length: steps + 1 }, (_, index) => (
    index === steps ? 1 : Math.round(at((index / steps) * (durationMs / 1000)) * 1e4) / 1e4
  ));
  const overshoot = zeta < 1 ? Math.exp((-Math.PI * zeta) / Math.sqrt(1 - zeta * zeta)) : 0;
  return { points, durationMs, overshoot };
}

export function toLinear(points) {
  return `linear(${points.join(', ')})`;
}

export function renderMotionBlock() {
  const springs = Object.entries(SPRINGS).map(([name, spec]) => ({ name, ...sampleSpring(spec) }));
  return [
    START,
    ':root {',
    ...springs.map(({ name, points }) => `  --js-ease-spring-${name}: ${toLinear(points)};`),
    ...springs.map(({ name, durationMs }) => `  --js-duration-spring-${name}: ${Math.round(durationMs / 10) * 10}ms;`),
    '}',
    '',
    '@supports not (transition-timing-function: linear(0, 1)) {',
    '  :root {',
    ...springs.map(({ name }) => `    --js-ease-spring-${name}: ${FALLBACKS[name]};`),
    '  }',
    '}',
    END
  ].join('\n');
}

const normalize = (text) => text.replace(/\r\n/g, '\n');

function blockRange(css) {
  const from = css.indexOf(START);
  const to = css.indexOf(END, from + 1);
  return from < 0 || to < 0 ? null : [from, to + END.length];
}

/** One unit in the fourth decimal: Math.exp and Math.cos may differ in the last place between engines. */
const POINT_TOLERANCE = 1.5e-4;

function sameLine(actual, expected) {
  if (actual === undefined || expected === undefined) return actual === expected;
  if (actual.trim() === expected.trim()) return true;
  const parts = [actual, expected].map((line) => line.trim().split(/linear\(|\);$/));
  if (parts[0].length !== 3 || parts[1].length !== 3 || parts[0][0] !== parts[1][0]) return false;
  const [found, wanted] = parts.map(([, points]) => points.split(',').map(Number));
  return found.length === wanted.length && found.every((point, index) => Math.abs(point - wanted[index]) <= POINT_TOLERANCE);
}

/** Problems with the generated block in `cssText`; empty when it matches this generator. */
export function checkMotionTokens(cssText) {
  const css = normalize(cssText);
  const range = blockRange(css);
  if (!range) return ['tokens.css has no generated motion block'];
  const actual = css.slice(...range).split('\n');
  const expected = renderMotionBlock().split('\n');
  const problems = [];
  for (let line = 0; line < Math.max(actual.length, expected.length); line += 1) {
    if (sameLine(actual[line], expected[line])) continue;
    problems.push(`motion block line ${line + 1}: expected ${JSON.stringify(expected[line] ?? '')}, found ${JSON.stringify(actual[line] ?? '')}`);
  }
  return problems;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const source = readFileSync(TOKENS, 'utf8');
  if (process.argv.includes('--check')) {
    const problems = checkMotionTokens(source);
    if (problems.length) {
      console.error(`Motion tokens stale; run npm run motion:generate\n${problems.join('\n')}`);
      process.exitCode = 1;
    }
  } else {
    const eol = source.includes('\r\n') ? '\r\n' : '\n';
    const css = normalize(source);
    const range = blockRange(css);
    if (!range) throw new Error('tokens.css has no generated motion block markers');
    writeFileSync(TOKENS, (css.slice(0, range[0]) + renderMotionBlock() + css.slice(range[1])).replace(/\n/g, eol));
  }
}
