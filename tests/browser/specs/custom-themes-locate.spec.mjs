import assert from 'node:assert/strict';
import test from 'node:test';
import { click, input } from '../custom-themes/cdp.mjs';
import { legacyCdp, useBrowser, withFixture } from '../support/harness.mjs';

// Theme editor "Locate": the owner flashes one token through the real BroadcastChannel preview path; a second
// renderer must see the highlight then the real draft, and Save afterwards must persist the real color.
useBrowser();

// The shell window gives the Settings panel the window height, so the panel (not the document) scrolls.
const SHELL_LAYOUT = 'html,body{height:100%;margin:0} body>nav,body>output{display:none} #app{height:100%}';

// Runs in the page: where the focused control sits relative to the usage dock after a keyboard focus move.
async function focusStop() {
  await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  const node = document.activeElement;
  const dock = document.querySelector('.theme-usage-dock');
  const scroller = document.querySelector('.settings-panel');
  const style = getComputedStyle(scroller);
  const stickLine = scroller.getBoundingClientRect().top + parseFloat(style.borderTopWidth) + parseFloat(style.paddingTop);
  const box = node.getBoundingClientRect();
  const cover = dock.getBoundingClientRect();
  return {
    name: node.getAttribute('aria-label') || node.closest('label')?.textContent.trim() || node.textContent.trim().slice(0, 40) || node.tagName,
    inEditor: !!node.closest('.theme-editor'),
    afterDock: !dock.contains(node) && !!(dock.compareDocumentPosition(node) & Node.DOCUMENT_POSITION_FOLLOWING),
    field: [...document.querySelectorAll('.theme-color-field')].indexOf(node.closest('.theme-color-field')),
    overlap: Math.max(0, Math.min(box.bottom, cover.bottom) - Math.max(box.top, cover.top)),
    // Stuck: held at the scroller's top although its place in the flow has scrolled above it.
    stuck: Math.abs(cover.top - stickLine) <= 1 && scroller.scrollTop > Number(dock.dataset.testFlowOffset) + 1
  };
}

test('Shift+Tab through the editor never leaves focus under the stuck usage dock; the map arrow animation ends', { timeout: 120_000 }, async () => {
  const contextOptions = { viewport: { width: 1100, height: 760 }, reducedMotion: 'no-preference' };
  await withFixture('custom-themes', 'dock', { contextOptions }, async ({ page, base }) => {
    await page.goto(`${base}?surface=settings`);
    await page.waitForFunction('!!window.themeFixture');
    await page.addStyleTag({ content: SHELL_LAYOUT });
    await page.getByRole('button', { name: 'Create copy' }).click();
    await page.getByRole('textbox', { name: 'Theme name' }).waitFor();
    await page.locator('.theme-advanced > summary').click();

    await page.getByRole('textbox', { name: 'Accent hex' }).focus();
    await page.locator('.theme-usage-dock [data-spotlit]').first().waitFor();
    const arrows = await page.evaluate(() => [...document.querySelectorAll('.theme-usage-dock [data-spotlit]:not(.backdrop)')]
      .map((node) => { const style = getComputedStyle(node, '::before'); return { name: style.animationName, count: style.animationIterationCount }; }));
    assert.ok(arrows.length > 0, 'a spotlit region draws an arrow');
    for (const arrow of arrows) {
      assert.notEqual(arrow.name, 'none', 'the arrow animates when motion is allowed');
      assert.ok(Number.isFinite(Number(arrow.count)) && Number(arrow.count) > 0, `arrow iteration count is finite, got ${arrow.count}`);
    }

    const layout = await page.evaluate(() => {
      const scroller = document.querySelector('.settings-panel');
      const dock = document.querySelector('.theme-usage-dock');
      scroller.scrollTop = 0;
      const style = getComputedStyle(scroller);
      dock.dataset.testFlowOffset = String(dock.getBoundingClientRect().top - scroller.getBoundingClientRect().top
        - parseFloat(style.borderTopWidth) - parseFloat(style.paddingTop));
      return { overflowY: style.overflowY, scrollHeight: scroller.scrollHeight, clientHeight: scroller.clientHeight,
        position: getComputedStyle(dock).position, fields: document.querySelectorAll('.theme-color-field').length };
    });
    assert.match(layout.overflowY, /auto|scroll/);
    assert.ok(layout.scrollHeight > layout.clientHeight * 2, `the panel scrolls (${layout.scrollHeight} in ${layout.clientHeight})`);
    assert.equal(layout.position, 'sticky');
    assert.ok(layout.fields > 20, `core and advanced fields are open (${layout.fields})`);

    await page.getByRole('button', { name: 'Save & apply' }).focus();
    const stops = [];
    let leftDockSection = false;
    // At most a handful of tab stops per field; the cap only guards against a focus trap.
    for (let step = 0; step < layout.fields * 8 && !leftDockSection; step += 1) {
      await page.keyboard.press('Shift+Tab');
      const stop = await page.evaluate(focusStop);
      if (stop.inEditor && stop.afterDock) stops.push(stop);
      else leftDockSection = true;
    }
    // Non-vacuous: the sweep walked back past every field, mostly with the dock stuck over the scrolled content.
    assert.ok(leftDockSection, 'sweep reached the controls above the dock');
    assert.equal(new Set(stops.map((stop) => stop.field).filter((index) => index >= 0)).size, layout.fields, 'every color field was visited');
    const stuck = stops.filter((stop) => stop.stuck).length;
    assert.ok(stuck >= layout.fields * 2, `dock was stuck for only ${stuck} of ${stops.length} stops`);
    const covered = stops.filter((stop) => stop.overlap > 0.5);
    assert.deepEqual(covered.map((stop) => `${stop.name}: ${stop.overlap.toFixed(1)}px`), [], `focused controls under the dock (${stops.length} stops)`);
  });
});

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
