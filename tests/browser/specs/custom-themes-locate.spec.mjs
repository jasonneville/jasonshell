import assert from 'node:assert/strict';
import test from 'node:test';
import { click, input } from '../custom-themes/cdp.mjs';
import { legacyCdp, useBrowser, withFixture } from '../support/harness.mjs';

// Theme editor "Locate": the owner flashes one token through the real BroadcastChannel preview path; a second
// renderer must see the highlight then the real draft, and Save afterwards must persist the real color.
useBrowser();

// The shell window gives the Settings panel the window height, so the panel (not the document) scrolls.
const SHELL_LAYOUT = 'html,body{height:100%;margin:0} body>nav,body>output{display:none} #app{height:100%}';

// Runs in the page: where the focused control sits relative to the Live preview region after a keyboard focus move.
// The preview is a side column (sticky) on wide panels and stacks above the editor when the editor container is narrow;
// either way a focused control must never sit under it.
async function focusStop() {
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  const node = document.activeElement;
  const preview = document.querySelector('.theme-editor [role="region"][aria-label="Live preview"]');
  const box = node.getBoundingClientRect();
  const cover = preview.getBoundingClientRect();
  const scroller = document.querySelector('.settings-content');
  const view = scroller.getBoundingClientRect();
  return {
    name: node.getAttribute('aria-label') || node.closest('label')?.textContent.trim() || node.textContent.trim().slice(0, 40) || node.tagName,
    inEditor: !!node.closest('.theme-editor'),
    inPreview: preview.contains(node),
    field: [...document.querySelectorAll('.theme-color-field')].indexOf(node.closest('.theme-color-field')),
    overlapX: Math.max(0, Math.min(box.right, cover.right) - Math.max(box.left, cover.left)),
    overlapY: Math.max(0, Math.min(box.bottom, cover.bottom) - Math.max(box.top, cover.top)),
    // The focused control is inside the scroller's viewport (focus scrolled it into view, not behind the preview).
    visible: box.bottom > view.top && box.top < view.bottom
  };
}

for (const [label, width] of [['wide side-by-side', 1100], ['narrow stacked', 640]]) {
  test(`Shift+Tab through the editor never leaves focus under the Live preview (${label}); Locate shows the preview`, { timeout: 120_000 }, async () => {
    const contextOptions = { viewport: { width, height: 760 }, reducedMotion: 'no-preference' };
    await withFixture('custom-themes', `preview-${width}`, { contextOptions }, async ({ page, base }) => {
      await page.goto(`${base}?surface=settings`);
      await page.waitForFunction('!!window.themeFixture');
      await page.addStyleTag({ content: SHELL_LAYOUT });
      await page.getByRole('navigation', { name: 'Settings sections' }).getByRole('button', { name: /^Appearance/ }).click();
      await page.getByRole('button', { name: 'Create copy' }).click();
      await page.getByRole('textbox', { name: 'Theme name' }).waitFor();
      await page.locator('.theme-advanced > summary').click();
      // Component groups are closed by default; open every one so all slot fields are reachable.
      const groups = page.locator('.theme-component-group > summary');
      for (let index = 0, count = await groups.count(); index < count; index++) await groups.nth(index).click();

      const preview = page.locator('.theme-editor [role="region"][aria-label="Live preview"]');
      await preview.waitFor();
      await page.getByRole('textbox', { name: 'Accent hex' }).focus();
      await preview.locator('[data-spotlit]').first().waitFor();
      const arrows = await page.evaluate(() => [...document.querySelectorAll('.theme-editor [aria-label="Live preview"] [data-spotlit]:not(.backdrop)')]
        .map((node) => { const style = getComputedStyle(node, '::before'); return { name: style.animationName, count: style.animationIterationCount }; }));
      assert.ok(arrows.length > 0, 'a spotlit region draws an arrow');
      for (const arrow of arrows) {
        assert.notEqual(arrow.name, 'none', 'the arrow animates when motion is allowed');
        assert.ok(Number.isFinite(Number(arrow.count)) && Number(arrow.count) > 0, `arrow iteration count is finite, got ${arrow.count}`);
      }

      const layout = await page.evaluate(() => {
        const scroller = document.querySelector('.settings-content');
        const region = document.querySelector('.theme-editor [aria-label="Live preview"]');
        scroller.scrollTop = 0;
        return { overflowY: getComputedStyle(scroller).overflowY, scrollHeight: scroller.scrollHeight, clientHeight: scroller.clientHeight,
          position: getComputedStyle(region).position, fields: document.querySelectorAll('.theme-color-field').length };
      });
      assert.match(layout.overflowY, /auto|scroll/);
      assert.ok(layout.scrollHeight > layout.clientHeight * 1.5, `the page scrolls (${layout.scrollHeight} in ${layout.clientHeight})`);
      assert.ok(layout.fields > 20, `core and advanced fields are open (${layout.fields})`);
      if (width >= 1000) assert.equal(layout.position, 'sticky', 'the preview stays in view beside the controls');

      await page.getByRole('button', { name: 'Save & apply' }).focus();
      const stops = [];
      let leftEditor = false;
      // At most a handful of tab stops per field; the cap only guards against a focus trap.
      for (let step = 0; step < layout.fields * 8 && !leftEditor; step += 1) {
        await page.keyboard.press('Shift+Tab');
        const stop = await page.evaluate(focusStop);
        if (stop.inEditor && !stop.inPreview) stops.push(stop); else leftEditor = true;
      }
      assert.ok(leftEditor, 'sweep reached the controls above the editor');
      assert.equal(new Set(stops.map((stop) => stop.field).filter((index) => index >= 0)).size, layout.fields, 'every color field was visited');
      const covered = stops.filter((stop) => stop.overlapX > 0.5 && stop.overlapY > 0.5);
      assert.deepEqual(covered.map((stop) => `${stop.name}: ${stop.overlapX.toFixed(1)}x${stop.overlapY.toFixed(1)}px`), [], `focused controls under the preview (${stops.length} stops)`);
      assert.deepEqual(stops.filter((stop) => !stop.visible).map((stop) => stop.name), [], 'every focused control is scrolled into view');

      // Locate rings the preview and keeps it on screen.
      await page.getByRole('button', { name: 'Locate Accent' }).click();
      await page.waitForFunction(() => document.querySelector('.theme-editor [aria-label="Live preview"]')?.hasAttribute('data-locating'));
      const shown = await page.evaluate(() => {
        const box = document.querySelector('.theme-editor [aria-label="Live preview"]').getBoundingClientRect();
        const view = document.querySelector('.settings-content').getBoundingClientRect();
        return box.bottom > view.top && box.top < view.bottom;
      });
      assert.equal(shown, true, 'the located preview is visible');
    });
  });
}

const MAGENTA = 'rgb(255, 0, 255)';
const LIME = 'rgb(0, 255, 102)';
const DRAFT = 'rgb(18, 52, 86)';

test('Locate Accent highlights a second renderer, restores the draft, and Save persists the real color', { timeout: 120_000 }, async () => {
  await withFixture('custom-themes', 'locate', { failOnPageError: false }, async ({ context, base, page: first, newPage }) => {
    async function open(surface, reuse) {
      const playwrightPage = reuse ? await newPage() : first;
      const result = await legacyCdp(context, playwrightPage);
      await playwrightPage.goto(`${base}?surface=${surface}`);
      await result.wait('!!window.themeFixture');
      return result;
    }
    const owner = await open('settings', false);
    await owner.evaluate('localStorage.clear(); location.reload()');
    await owner.wait('!!window.themeFixture');
    const observer = await open('observer', true);
    const original = await observer.evaluate('themeFixture.snapshot().accent');

    await click(owner, 'Create copy');
    await owner.wait(`!!document.querySelector('input[aria-label="Accent hex"]')`);
    await input(owner, 'Theme name', 'Locate journey');
    await input(owner, 'Accent hex', '#123456');
    await observer.wait(`themeFixture.snapshot().accent === ${JSON.stringify(DRAFT)}`);

    await observer.evaluate(`(() => { window.__accents = []; window.__sampler = setInterval(() => { const a = themeFixture.snapshot().accent; const l = window.__accents; if (l[l.length - 1] !== a) l.push(a); }, 20); })()`);
    await owner.evaluate(`document.querySelector('button[aria-label="Locate Accent"]').click()`);
    assert.equal(await owner.evaluate(`document.querySelector('button[aria-label="Locate Accent"]').getAttribute('aria-pressed')`), 'true');
    await observer.wait(`window.__accents.includes(${JSON.stringify(MAGENTA)})`);
    await observer.wait(`window.__accents.includes(${JSON.stringify(LIME)})`, 5000);
    // The pulse ends on the real draft, and the owner's own appearance never kept the highlight.
    await observer.wait(`themeFixture.snapshot().accent === ${JSON.stringify(DRAFT)} && window.__accents.length >= 3`, 8000);
    await owner.wait(`themeFixture.snapshot().accent === ${JSON.stringify(DRAFT)}`);
    await owner.wait(`document.querySelector('button[aria-label="Locate Accent"]').getAttribute('aria-pressed') === 'false'`);
    assert.equal(await owner.evaluate(`document.querySelector('input[aria-label="Accent hex"]').value.toLowerCase()`), '#123456');
    assert.equal((await owner.evaluate('themeFixture.snapshot().saved')), null, 'flash writes nothing');

    // Save while a flash is running: the persisted color is the real draft, never the highlight.
    await owner.evaluate(`document.querySelector('button[aria-label="Locate Accent"]').click()`);
    await observer.wait(`[${JSON.stringify(MAGENTA)}, ${JSON.stringify(LIME)}].includes(themeFixture.snapshot().accent)`, 5000);
    await click(owner, 'Save & apply');
    await owner.wait(`!!themeFixture.snapshot().saved`);
    const saved = JSON.parse(await owner.evaluate('themeFixture.snapshot().saved'));
    const theme = saved.customThemes.find(item => item.label === 'Locate journey');
    assert.ok(theme, 'theme saved');
    assert.match(theme.palette['--js-color-accent'], /^#123456(?:ff)?$/i);
    assert.doesNotMatch(JSON.stringify(saved), /#ff00ff|#00ff66/i);
    await observer.wait(`themeFixture.snapshot().accent === ${JSON.stringify(DRAFT)}`, 5000);
    const after = await observer.evaluate('new Promise(r => setTimeout(r, 1200)).then(() => themeFixture.snapshot().accent)');
    assert.equal(after, DRAFT, 'no highlight resurfaces after Save closes the editor');
    assert.notEqual(DRAFT, original);
    await observer.evaluate('clearInterval(window.__sampler)');
  });
});
