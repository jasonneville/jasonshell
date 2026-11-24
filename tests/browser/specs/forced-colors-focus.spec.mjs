import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// VIS-10 journey: with forced-colors emulation, every keyboard focus stop of real production controls must
// still paint a non-none outline (Chromium forces box-shadow to none, so a box-shadow-only ring disappears).
useBrowser();

const pages = [
  { name: 'base controls + context menu', query: '', minimumStops: 8 },
  { name: 'confirm dialog', query: '?dialog=1', minimumStops: 2 },
];

const stopInfo = `(() => { const el = document.activeElement; if (!el || el === document.body) return null; const s = getComputedStyle(el);
  return { label: (el.getAttribute('aria-label') || el.textContent || el.tagName).trim().slice(0, 30), tag: el.tagName, visible: el.matches(':focus-visible'),
    wrapperOutlineWidth: el.closest('.process-filter') && el.closest('.process-filter') !== el ? (getComputedStyle(el.closest('.process-filter')).outlineStyle === 'none' ? 0 : parseFloat(getComputedStyle(el.closest('.process-filter')).outlineWidth)) : null,
    outlineStyle: s.outlineStyle, outlineWidth: parseFloat(s.outlineWidth), outlineColor: s.outlineColor, boxShadow: s.boxShadow }; })()`;

test('every keyboard focus stop keeps a visible outline under forced-colors emulation', async () => {
  await withFixture('forced-colors-focus', 'focus-outline', { contextOptions: { forcedColors: 'active', viewport: { width: 900, height: 650 } } }, async ({ page, base }) => {
    const failures = [];
    for (const theme of ['base-dark', 'base-light']) {
      for (const fixture of pages) {
        await page.goto(`${base}${fixture.query}${fixture.query ? '&' : '?'}theme=${theme}`);
        await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
        assert.equal(await page.evaluate("matchMedia('(forced-colors: active)').matches"), true, 'forced-colors emulation must be active');
        const seen = new Map();
        const first = await page.evaluate(stopInfo);
        if (first) seen.set(first.label, first);
        for (let i = 0; i < 14; i++) {
          await page.keyboard.press('Tab');
          const current = await page.evaluate(stopInfo);
          if (current) seen.set(current.label, current);
        }
        assert.ok(seen.size >= fixture.minimumStops, `${fixture.name}/${theme}: expected >= ${fixture.minimumStops} focus stops, saw ${[...seen.keys()].join(', ')}`);
        for (const info of seen.values()) {
          // Wrapper-owned input: exactly one ring (the wrapper's), never wrapper + input stacked.
          if (info.wrapperOutlineWidth !== null) {
            const inputRing = info.outlineStyle !== 'none' && info.outlineWidth > 0;
            if (!(info.wrapperOutlineWidth > 0)) failures.push(`${theme} ${fixture.name}: ${info.label} wrapper shows no ring in forced-colors`);
            else if (inputRing) failures.push(`${theme} ${fixture.name}: ${info.label} shows two rings (wrapper and input)`);
            continue;
          }
          if (!info.visible) failures.push(`${theme} ${fixture.name}: ${info.label} was not :focus-visible after keyboard Tab`);
          else if (info.outlineStyle === 'none' || !(info.outlineWidth > 0)) failures.push(`${theme} ${fixture.name}: ${info.label} (${info.tag}) has no outline in forced-colors (${info.outlineStyle} ${info.outlineWidth}px)`);
        }
      }
    }
    assert.deepEqual(failures, [], `Focus indicator vanished in forced-colors:\n${failures.join('\n')}`);
  });
});
