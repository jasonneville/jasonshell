import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// VIS-11 / VIS-27 journeys. Lane B acceptance:
//  - forced-colors: selected/pressed/current states resolve to Highlight bg + HighlightText fg, disabled to GrayText.
//  - prefers-contrast: more (no forced colors): states keep opaque theme colors AND a visible opaque border.
//  - Stack git status badges in light themes meet WCAG 3:1 against the panel surface.
useBrowser();

const open = async (page, base, query) => {
  await page.goto(`${base}?${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
};

const stateProbe = `(() => {
  const probe = (prop, keyword) => { const el = document.createElement('i'); el.style[prop] = keyword; document.body.append(el); const v = getComputedStyle(el)[prop]; el.remove(); return v; };
  const read = (id) => { const el = document.getElementById(id); const s = getComputedStyle(el); const r = el.getBoundingClientRect();
    return { bg: s.backgroundColor, fg: s.color, bw: parseFloat(s.borderTopWidth), bs: s.borderTopStyle, bc: s.borderTopColor,
      os: s.outlineStyle, ow: parseFloat(s.outlineWidth), oc: s.outlineColor, shadow: s.boxShadow, adjust: s.forcedColorAdjust, w: r.width, h: r.height }; };
  return { highlight: probe('backgroundColor', 'Highlight'), highlightText: probe('color', 'HighlightText'), grayText: probe('color', 'GrayText'),
    selected: read('selected-row'), pressed: read('pressed-button'), current: read('current-button'), tab: read('tab-leaf'), row: read('row-leaf'),
    disabled: read('disabled-button'), plain: read('plain-row'), activeContainer: read('active-container'), selectedContainer: read('selected-container'),
    stackRow: read('stack-row'), stackBadge: read('stack-badge'), stackMuted: read('stack-muted') };
})()`;

const LEAVES = ['selected', 'pressed', 'current', 'tab', 'row'];

test('forced-colors: selected, pressed and current states use Highlight/HighlightText; disabled uses GrayText', async () => {
  await withFixture('contrast-modes', 'forced-colors-states', { contextOptions: { forcedColors: 'active', viewport: { width: 700, height: 500 } } }, async ({ page, base }) => {
    for (const theme of ['base-dark', 'base-light']) {
      await open(page, base, `theme=${theme}`);
      assert.equal(await page.evaluate("matchMedia('(forced-colors: active)').matches"), true);
      const r = await page.evaluate(stateProbe);
      for (const key of [...LEAVES, 'stackRow']) {
        assert.equal(r[key].bg, r.highlight, `${theme}: ${key} background must be Highlight (got ${r[key].bg})`);
        assert.equal(r[key].fg, r.highlightText, `${theme}: ${key} text must be HighlightText (got ${r[key].fg})`);
      }
      assert.equal(r.disabled.fg, r.grayText, `${theme}: disabled text must be GrayText (got ${r.disabled.fg})`);
      assert.notEqual(r.plain.bg, r.highlight, `${theme}: unselected row must not look selected`);
    }
  });
});

test('forced-colors: .selected/.active containers (non-leaf) do not get Highlight or forced-color-adjust:none', async () => {
  await withFixture('contrast-modes', 'forced-colors-containers', { contextOptions: { forcedColors: 'active', viewport: { width: 700, height: 500 } } }, async ({ page, base }) => {
    for (const theme of ['base-dark', 'base-light']) {
      await open(page, base, `theme=${theme}`);
      const r = await page.evaluate(stateProbe);
      for (const key of ['activeContainer', 'selectedContainer']) {
        assert.notEqual(r[key].adjust, 'none', `${theme}: ${key} must keep forced-color-adjust:auto`);
        assert.notEqual(r[key].bg, r.highlight, `${theme}: ${key} must not paint a Highlight background`);
      }
    }
  });
});

test('forced-colors: badge and muted text inside a selected Stack row compute to HighlightText', async () => {
  await withFixture('contrast-modes', 'forced-colors-stack-row', { contextOptions: { forcedColors: 'active', viewport: { width: 700, height: 500 } } }, async ({ page, base }) => {
    for (const theme of ['base-dark', 'base-light']) {
      await open(page, base, `theme=${theme}`);
      const r = await page.evaluate(stateProbe);
      assert.equal(r.stackBadge.fg, r.highlightText, `${theme}: git badge inside the selected row must be HighlightText, not its own hue (got ${r.stackBadge.fg})`);
      assert.equal(r.stackMuted.fg, r.highlightText, `${theme}: muted text inside the selected row must be HighlightText (got ${r.stackMuted.fg})`);
    }
  });
});

test('prefers-contrast: more (forced-colors off): selected states gain an opaque outline/inset ring with no layout shift', async () => {
  await withFixture('contrast-modes', 'contrast-more-states', { contextOptions: { contrast: 'no-preference', forcedColors: 'none', viewport: { width: 700, height: 500 } } }, async ({ page, base }) => {
    for (const theme of ['base-dark', 'base-light']) {
      await page.emulateMedia({ contrast: 'no-preference', forcedColors: 'none' });
      await open(page, base, `theme=${theme}`);
      const before = await page.evaluate(stateProbe);
      await page.emulateMedia({ contrast: 'more', forcedColors: 'none' });
      assert.equal(await page.evaluate("matchMedia('(prefers-contrast: more)').matches"), true);
      assert.equal(await page.evaluate("matchMedia('(forced-colors: active)').matches"), false, 'forced-colors must be off for this test');
      const r = await page.evaluate(stateProbe);
      const alpha = (c) => parseColor(c).alpha;
      const sameColor = (a, b) => { const [x, y] = [parseColor(a).rgb, parseColor(b).rgb]; return x.every((v, i) => Math.abs(v - y[i]) < 1); };
      for (const key of LEAVES) {
        const s = r[key];
        const outline = s.os !== 'none' && s.ow >= 1 && alpha(s.oc) === 1 && !sameColor(s.oc, s.bg);
        const ring = /inset/.test(s.shadow) && s.shadow !== 'none' && (() => { const c = s.shadow.match(/(?:rgba?|color)\([^)]*\)/); return Boolean(c) && alpha(c[0]) === 1 && !sameColor(c[0], s.bg); })();
        assert.ok(outline || ring, `${theme}: ${key} needs an opaque outline (>=1px, differing from bg) or an inset box-shadow ring under prefers-contrast:more (outline ${s.os} ${s.ow}px ${s.oc}; shadow ${s.shadow})`);
        assert.equal(alpha(s.fg), 1, `${theme}: ${key} text must be opaque (${s.fg})`);
        assert.equal(s.bw, before[key].bw, `${theme}: ${key} border width must not change (no border shorthand)`);
        assert.deepEqual([s.w, s.h], [before[key].w, before[key].h], `${theme}: ${key} box size must be identical with and without contrast:more`);
      }
      assert.notEqual(r.selected.bg, r.highlight, `${theme}: prefers-contrast:more alone keeps theme colors, not Highlight`);
    }
  });
});

const channel = (v) => { const s = v / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; };
const luminance = ([r, g, b]) => 0.2126 * channel(r) + 0.7152 * channel(g) + 0.0722 * channel(b);
const ratio = (a, b) => { const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x); return (hi + 0.05) / (lo + 0.05); };
// Strict computed-color parser: rgb()/rgba() (0-255) and color(srgb ...) (0-1). Anything else (oklch, lab, a
// keyword, NaN channels) throws instead of silently producing NaN. In-page values are first normalized to sRGB.
function parseColor(c) {
  const fail = () => { throw new Error(`Unparseable computed color: ${JSON.stringify(c)}`); };
  const m = typeof c === 'string' ? c.trim().match(/^(rgba?|color\(srgb)\s*\(?([^)]+)\)$/i) : null;
  if (!m) fail();
  const scale = m[1].toLowerCase().startsWith('color') ? 255 : 1;
  const parts = m[2].split(/[\s,/]+/).filter(Boolean).map((v) => (v.endsWith('%') ? Number(v.slice(0, -1)) * (scale === 255 ? 1 / 100 : 2.55) : Number(v)));
  if (parts.length < 3 || parts.length > 4 || parts.some((v) => !Number.isFinite(v))) fail();
  const rgb = parts.slice(0, 3).map((v) => v * scale);
  if (rgb.some((v) => v < -0.5 || v > 255.5)) fail();
  return { rgb, alpha: parts.length === 4 ? parts[3] : 1 };
}
const parse = (c) => parseColor(c).rgb;

test('light themes: every Stack git status badge reaches 3:1 against the panel surface', async () => {
  await withFixture('contrast-modes', 'git-badge-light', { contextOptions: { viewport: { width: 700, height: 500 } } }, async ({ page, base }) => {
    const failures = [];
    for (const theme of ['base-light', 'atom-one-light', 'solarized-light', 'github-light', 'gruvbox-light']) {
      await open(page, base, `view=badges&theme=${theme}`);
      const data = await page.evaluate(`(() => {
        const rgb = (c) => { const x = document.createElement('canvas').getContext('2d'); x.fillStyle = '#010203'; x.fillStyle = c; x.fillRect(0, 0, 1, 1); const d = x.getImageData(0, 0, 1, 1).data; if (c !== '#010203' && d[0] === 1 && d[1] === 2 && d[2] === 3) throw new Error('canvas could not parse ' + c); return 'rgba(' + d[0] + ', ' + d[1] + ', ' + d[2] + ', ' + (d[3] / 255) + ')'; };
        const panel = rgb(getComputedStyle(document.querySelector('.stack-git-panel')).backgroundColor);
        return { panel, badges: ['added','modified','deleted','renamed','untracked','conflict'].map((s) => [s, rgb(getComputedStyle(document.getElementById('badge-' + s)).color)]) };
      })()`);
      const bg = parse(data.panel);
      for (const [status, color] of data.badges) {
        const value = ratio(parse(color), bg);
        if (value < 3) failures.push(`${theme} ${status}: ${value.toFixed(2)}:1 (${color} on ${data.panel})`);
      }
    }
    assert.deepEqual(failures, [], `Git status badge contrast < 3:1 in light themes:\n${failures.join('\n')}`);
  });
});

test('forced-colors: production Tabs selected tab is Highlight and its ::after indicator is a visible HighlightText bar', async () => {
  await withFixture('contrast-modes', 'forced-colors-tabs', { contextOptions: { forcedColors: 'active', viewport: { width: 700, height: 500 } } }, async ({ page, base }) => {
    for (const theme of ['base-dark', 'base-light']) {
      await open(page, base, `view=tabs&theme=${theme}`);
      assert.equal(await page.evaluate("matchMedia('(forced-colors: active)').matches"), true);
      const r = await page.evaluate(`(() => {
        const probe = (prop, keyword) => { const el = document.createElement('i'); el.style[prop] = keyword; document.body.append(el); const v = getComputedStyle(el)[prop]; el.remove(); return v; };
        const tab = document.querySelector('[role=tab][aria-selected=true]');
        const after = getComputedStyle(tab, '::after');
        const other = document.querySelector('[role=tab][aria-selected=false]');
        return { found: Boolean(tab), highlight: probe('backgroundColor', 'Highlight'), highlightText: probe('backgroundColor', 'HighlightText'),
          tabBg: getComputedStyle(tab).backgroundColor, afterBg: after.backgroundColor, afterContent: after.content, afterAdjust: after.forcedColorAdjust,
          afterW: parseFloat(after.width), afterH: parseFloat(after.height), unselectedAfter: getComputedStyle(other, '::after').content };
      })()`);
      assert.equal(r.found, true, 'selected tab must render');
      assert.equal(r.tabBg, r.highlight, `${theme}: selected tab background must be Highlight (got ${r.tabBg})`);
      assert.notEqual(r.afterContent, 'none', `${theme}: selected tab must render its ::after indicator`);
      assert.equal(r.afterBg, r.highlightText, `${theme}: indicator must resolve to HighlightText (got ${r.afterBg})`);
      assert.ok(r.afterW > 0 && r.afterH > 0, `${theme}: indicator must have a non-zero size (${r.afterW}x${r.afterH})`);
      assert.notEqual(r.afterBg, r.tabBg, `${theme}: indicator must differ from the tab's Highlight background`);
      assert.equal(r.unselectedAfter, 'none', `${theme}: unselected tab must have no indicator`);
    }
  });
});
