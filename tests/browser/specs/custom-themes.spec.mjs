import assert from 'node:assert/strict';
import test from 'node:test';
import { COMPONENT_THEME_SLOTS } from '../../support/componentThemeSlots.mjs';
import { click, input, press, selectTheme } from '../custom-themes/cdp.mjs';
import { resultsPath } from '../support/browser.mjs';
import { legacyCdp, useBrowser, withFixture } from '../support/harness.mjs';

// Custom theme editor journeys across real pages sharing one browser context (BroadcastChannel presence, storage,
// quota failure, restart, delete, hostile colors). Converted from the CDP runner; every check is kept and all must pass.
useBrowser();

test('custom theme editor journeys', { timeout: 170_000 }, async () => {
  await withFixture('custom-themes', 'journeys', { failOnPageError: false }, async ({ context, base, page: first, newPage }) => {
    const pages = [];
    const report = { checks: [], failures: [], screenshots: [], equivalence: null };
    let reusedFirst = false;
    async function page(surface) {
      const playwrightPage = reusedFirst ? await newPage() : first;
      reusedFirst = true;
      const result = await legacyCdp(context, playwrightPage);
      result.playwright = playwrightPage;
      await playwrightPage.goto(`${base}?surface=${surface}`);
      pages.push(result);
      await result.wait('!!window.themeFixture');
      return result;
    }
    async function screenshot(p, name) {
      const file = resultsPath('custom-themes', `${name}.png`);
      await p.playwright.screenshot({ path: file, fullPage: true });
      report.screenshots.push(file);
    }
const snap = p => p.evaluate('themeFixture.snapshot()');
async function check(name, run) {
  if (await run() === false) { report.failures.push(name); console.error(`FAIL ${name}`); }
  else { report.checks.push(name); console.log(`PASS ${name}`); }
}
async function color(p, value) { await p.wait(`themeFixture.snapshot().accent === ${JSON.stringify(value)}`); }
async function newDraft(p, name, accent) {
  await click(p, 'Create copy');
  await p.wait(`!!document.querySelector('input[aria-label="Accent hex"]')`);
  await input(p, 'Theme name', name);
  await input(p, 'Accent hex', accent);
}


    const owner = await page('settings');
    await owner.evaluate('localStorage.clear(); location.reload()');
    await owner.wait('!!window.themeFixture');
    const observer = await page('observer');
    await check('all 34 clones preserve all computed colors/composite geometry under default/strong/reduced preferences', async () => {
      report.equivalence = await observer.evaluate('themeFixture.cloneEquivalence()');
      // Keep the remaining critical journeys runnable when this independent
      // regression probe fails; final exit status below still fails the suite.
      if (report.equivalence.failures.length) console.error(`FAIL computed clone equivalence: ${report.equivalence.failures.length} mismatches`);
      assert.equal(report.equivalence.presets, 34);
      const tokensOk = report.equivalence.tokens === 38 + COMPONENT_THEME_SLOTS.length; // core tokens plus every component slot
      if (!tokensOk) console.error(`FAIL token count ${report.equivalence.tokens} != 38 + ${COMPONENT_THEME_SLOTS.length} component slots`);
      return report.equivalence.failures.length === 0 && tokensOk;
    });
    const original = await snap(observer);
    await check('valid preview propagates to separate real BroadcastChannel page without persistence', async () => {
      await newDraft(owner, 'Browser custom', '#123456');
      await color(observer, 'rgb(18, 52, 86)');
      assert.equal((await snap(observer)).saved, null);
      assert.deepEqual((await snap(observer)).storage, original.storage);
    });
    await screenshot(owner, 'custom-theme-editor-preview');
    await check('hide/show retains draft and invalid input retains last valid preview', async () => {
      await click(owner, 'Hide mounted surface');
      await click(owner, 'Show mounted surface');
      assert.equal(await owner.evaluate('document.querySelector(".theme-name input").value'), 'Browser custom');
      await input(owner, 'Accent hex', '#oops');
      assert.equal(await owner.evaluate(`document.querySelector('input[aria-label="Accent hex"]').getAttribute('aria-invalid')`), 'true');
      assert.equal((await snap(observer)).accent, 'rgb(18, 52, 86)');
      assert.deepEqual((await snap(owner)).storage, original.storage);
      await input(owner, 'Accent hex', '#123456');
    });
    const late = await page('observer');
    await check('late renderer joins current in-memory preview', async () => { await color(late, 'rgb(18, 52, 86)'); });
    await check('Cancel restores saved appearance everywhere and persists no draft', async () => {
      await click(owner, 'Cancel');
      await color(observer, original.accent); await color(late, original.accent);
      assert.equal((await snap(owner)).saved, null);
    });
    await check('320/360px color rows fit without alpha/reset overlap or viewport overflow', async () => {
      await newDraft(owner, 'Responsive fields', '#123456');
      for (const width of [360, 320]) {
        await owner.send('Emulation.setDeviceMetricsOverride', { width, height: 900, deviceScaleFactor: 1, mobile: false });
        const geometry = await owner.evaluate(`(() => { const overlap = (a,b) => a.left < b.right-.5 && a.right > b.left+.5 && a.top < b.bottom-.5 && a.bottom > b.top+.5; const fields=[...document.querySelectorAll('.theme-color-field')].filter(x=>x.getBoundingClientRect().height); return { viewport:innerWidth, page:document.documentElement.scrollWidth, bad:fields.flatMap(field=>{ const alpha=field.querySelector('.theme-alpha').getBoundingClientRect(), reset=field.querySelector('button').getBoundingClientRect(), input=field.querySelector('.theme-alpha input').getBoundingClientRect(), row=field.getBoundingClientRect(); return overlap(alpha,reset)||input.right>row.right+.5||reset.right>row.right+.5 ? [field.querySelector('strong').textContent] : []; }) }; })()`);
        assert.ok(geometry.page <= width, JSON.stringify(geometry));
        assert.deepEqual(geometry.bad, [], JSON.stringify(geometry));
        await screenshot(owner, `custom-theme-editor-${width}px`);
      }
      await owner.send('Emulation.clearDeviceMetricsOverride');
      await click(owner, 'Cancel');
    });
    await check('keyboard discard confirmation contains focus; Escape returns stable Theme button without hiding Settings', async () => {
      await newDraft(owner, 'Keyboard copy', '#123456');
      await owner.evaluate(`document.querySelector('[role="combobox"][aria-label="Theme"]').focus()`);
      for (const key of [' ', 'Home', 'ArrowDown', 'Enter']) await press(owner, key);
      await owner.wait('!!document.querySelector("[role=alertdialog]")');
      await owner.wait('document.activeElement?.textContent.trim() === "Keep editing"');
      await press(owner, 'Tab');
      assert.equal(await owner.evaluate('document.activeElement.textContent.trim()'), 'Discard & select');
      await press(owner, 'Escape');
      await owner.wait('!document.querySelector("[role=alertdialog]")');
      const focus = await owner.evaluate('({role:document.activeElement.getAttribute("role"),label:document.activeElement.getAttribute("aria-label"),tag:document.activeElement.tagName,hidden:document.querySelector("#app").hidden})');
      assert.deepEqual(focus, { role: 'combobox', label: 'Theme', tag: 'BUTTON', hidden: false });
      assert.deepEqual((await snap(owner)).storage, original.storage);
      await click(owner, 'Cancel');
    });
    await check('Save commits collection plus selection and fresh page hydrates saved custom before mount', async () => {
      await newDraft(owner, 'Saved browser custom', '#13579b');
      await click(owner, 'Save & apply');
      await color(observer, 'rgb(19, 87, 155)');
      const state = JSON.parse((await snap(observer)).saved);
      assert.equal(state.customThemes.length, 1);
      assert.equal(state.selectedId, state.customThemes[0].id);
      const fresh = await page('observer');
      await color(fresh, 'rgb(19, 87, 155)');
      assert.match((await snap(fresh)).bootstrap.accent, /13579b/i);
    });
    await check('renderer restart discards unsaved draft and restores saved-only custom colors', async () => {
      await click(owner, 'Edit theme');
      await input(owner, 'Accent hex', '#abcdef');
      await color(observer, 'rgb(171, 205, 239)');
      await owner.send('Page.reload');
      await owner.wait('!!window.themeFixture && !document.querySelector(".theme-name input")');
      await color(owner, 'rgb(19, 87, 155)'); await color(observer, 'rgb(19, 87, 155)');
      assert.equal(JSON.parse((await snap(owner)).saved).customThemes.length, 1);
    });
    await check('component slot: recoloring the taskbar active tile changes only that slot, saves, and survives reload', async () => {
      const paint = (p, token) => p.evaluate(`themeFixture.paint(${JSON.stringify(token)})`);
      const tile = '--js-taskbar-item-active-tint';
      const accentBefore = await paint(owner, '--js-color-accent');
      assert.equal(await paint(owner, tile), accentBefore, 'an untouched slot paints exactly like the accent it follows');
      await click(owner, 'Edit theme');
      await input(owner, 'Active tile hex', '#2a6f3b');
      await owner.wait(`themeFixture.paint(${JSON.stringify(tile)}) === 'rgb(42, 111, 59)'`);
      assert.equal(await paint(owner, '--js-color-accent'), accentBefore, 'accent is not touched by a slot edit');
      assert.equal(await paint(owner, '--js-terminal-tab-active-tint'), accentBefore, 'sibling slots keep following accent');
      await owner.wait(`themeFixture.paint(${JSON.stringify(tile)}) === 'rgb(42, 111, 59)'`);
      await click(owner, 'Save & apply');
      await owner.wait(`JSON.parse(themeFixture.snapshot().saved).customThemes[0].palette[${JSON.stringify(tile)}].toLowerCase().startsWith('#2a6f3b')`);
      assert.equal(await paint(observer, tile), 'rgb(42, 111, 59)', 'other windows follow the saved slot');
      assert.equal(await paint(observer, '--js-color-accent'), accentBefore);
      await owner.send('Page.reload');
      await owner.wait('!!window.themeFixture');
      await owner.wait(`themeFixture.paint(${JSON.stringify(tile)}) === 'rgb(42, 111, 59)'`);
      assert.equal(await paint(owner, '--js-color-accent'), accentBefore, 'accent survives reload unchanged');
    });
    await check('a rejected save retains draft/preview, emits truthful error and never changes the confirmed state', async () => {
      const before = (await snap(owner)).saved;
      await click(owner, 'Edit theme');
      await input(owner, 'Accent hex', '#2468ac');
      await color(observer, 'rgb(36, 104, 172)');
      // Rust refuses the next save (disk full): nothing is committed, so no window's cache moves either.
      await owner.evaluate("window.__mockRust = { failNextSave: 'Could not save theme; storage is unavailable or full' }");
      await click(owner, 'Save & apply');
      await owner.wait('!!document.querySelector(".theme-editor [role=alert]")');
      assert.equal((await snap(owner)).saved, before);
      assert.ok(await owner.evaluate('!!document.querySelector(".theme-name input")'));
      assert.equal((await snap(observer)).accent, 'rgb(36, 104, 172)');
      await click(owner, 'Cancel'); await color(observer, 'rgb(19, 87, 155)');
    });
    await check('strong focus/reduced transparency remain authoritative during custom preview; reset uses original palette', async () => {
      await click(owner, 'Strong focus rings'); await click(owner, 'Reduce transparency');
      await click(owner, 'Edit theme'); await input(owner, 'Accent hex', '#123456');
      await owner.wait('themeFixture.snapshot().focus.includes("4px")');
      const actual = await snap(owner);
      assert.equal(actual.overlay, actual.control);
      await click(owner, 'Reset colors');
      // Editing a saved custom retains its original source-copy baseline, not
      // the colors from its most recent Save.
      await color(owner, original.accent);
      const reset = await snap(owner);
      assert.ok(reset.focus.includes('4px')); assert.equal(reset.overlay, reset.control);
      await click(owner, 'Cancel');
    });
    await check('reduced transparency: linked slots follow the live generic role; an overridden slot keeps its color', async () => {
      const paint = (token) => owner.evaluate(`themeFixture.paint(${JSON.stringify(token)})`);
      if (await owner.evaluate('document.documentElement.dataset.shellTransparency') !== 'reduced') await click(owner, 'Reduce transparency');
      await owner.wait('document.documentElement.dataset.shellTransparency === "reduced"');
      await click(owner, 'Edit theme');
      // Untouched clone: slots resolve through the generic, which carries the reduced override.
      assert.equal(await paint('--js-taskbar-bg'), await paint('--js-bg-bar'), 'taskbar bg follows --js-bg-bar under reduced transparency');
      assert.equal(await paint('--js-taskbar-launcher-bg'), await paint('--js-color-surface-overlay'), 'launcher follows the overlay role under reduced transparency');
      assert.equal(await paint('--js-topbar-bg'), await paint('--js-bg-bar'));
      // Editing the core role moves the linked slots with it, and they still equal the generic.
      await input(owner, 'Raised surface hex', '#223344');
      await owner.wait(`themeFixture.paint('--js-bg-bar').startsWith('rgba(34, 51, 68')`); // the raised surface keeps its alpha
      assert.equal(await paint('--js-taskbar-bg'), await paint('--js-bg-bar'), 'linked taskbar bg tracks an edited role');
      // An explicit slot override survives reduced transparency.
      await input(owner, 'Launcher hex', '#336699');
      const overridden = (value) => /^rgba?\(51, 102, 153/.test(value); // alpha of the original overlay is kept
      for (let attempt = 0; attempt < 50 && !overridden(await paint('--js-taskbar-launcher-bg')); attempt++) await owner.wait('true', 200).catch(() => {});
      assert.ok(overridden(await paint('--js-taskbar-launcher-bg')), `launcher override lost under reduced transparency: ${await paint('--js-taskbar-launcher-bg')}`);
      assert.equal(await owner.evaluate('document.documentElement.dataset.shellTransparency'), 'reduced');
      await click(owner, 'Cancel');
    });
    await screenshot(owner, 'custom-theme-settings-saved');
    await check('presentation Reset clears preview/default preferences but preserves saved custom collection', async () => {
      const collection = JSON.parse((await snap(owner)).saved).customThemes;
      await click(owner, 'Edit theme'); await input(owner, 'Accent hex', '#123456');
      await click(owner, 'Reset presentation');
      await owner.wait('!document.querySelector(".theme-name input")');
      await color(observer, original.accent);
      const state = JSON.parse((await snap(owner)).saved);
      assert.equal(state.selectedId, 'base-dark'); assert.deepEqual(state.customThemes, collection);
      const preferences = JSON.parse((await snap(owner)).storage['jasonshell.uiPreferences']);
      assert.equal(preferences.strongFocusRing, false); assert.equal(preferences.reducedTransparency, false);
      await selectTheme(owner, 'Saved browser custom');
      await color(observer, 'rgb(19, 87, 155)');
    });
    await check('active delete Cancel is byte-identical; confirmation atomically restores Base Dark across pages', async () => {
      const before = (await snap(owner)).saved;
      await click(owner, 'Delete theme');
      await owner.wait('!!document.querySelector("[role=alertdialog]")');
      await click(owner, 'Cancel', 'document.querySelector("[role=alertdialog]")');
      assert.equal((await snap(owner)).saved, before);
      await click(owner, 'Delete theme');
      await click(owner, 'Delete theme', 'document.querySelector("[role=alertdialog]")');
      await observer.wait('JSON.parse(themeFixture.snapshot().saved).selectedId === "base-dark"');
      assert.deepEqual(JSON.parse((await snap(observer)).saved).customThemes, []);
      await color(observer, original.accent); await color(late, original.accent);
    });
    await check('independent recovery UI remains readable under same-color text/background custom preview', async () => {
      await newDraft(owner, 'Hostile but valid', '#000000');
      await input(owner, 'Background hex', '#000000'); await input(owner, 'Text hex', '#000000');
      const recovery = await owner.evaluate(`(() => { const editor = document.querySelector('.theme-editor'); const cancel = [...editor.querySelectorAll('button')].find(x=>x.textContent.trim()==='Cancel'); return {background:getComputedStyle(editor).backgroundColor,text:getComputedStyle(cancel).color}; })()`);
      assert.notEqual(recovery.background, recovery.text);
      assert.notEqual(recovery.text, 'rgb(0, 0, 0)');
      await screenshot(owner, 'custom-theme-recovery-hostile');
      await click(owner, 'Cancel');
    });
    await check('owner disappears without end packet: visible observer probes twice and restores saved colors', async () => {
      const doomed = await page('settings');
      await newDraft(doomed, 'Lost owner', '#345678');
      await color(observer, 'rgb(52, 86, 120)');
      // Simulate transport loss at teardown, not normal pagehide disposal. No
      // production state seam: only this renderer's outgoing end packet is lost.
      await doomed.evaluate(`window.actualPost = BroadcastChannel.prototype.postMessage; BroadcastChannel.prototype.postMessage = function(packet) { if(packet?.type !== 'end') return actualPost.call(this,packet); }`);
      await doomed.close();
      await observer.send('Page.bringToFront');
      await observer.evaluate('themeFixture.queryPresence()');
      await observer.wait('!themeFixture.snapshot().custom', 40_000);
      assert.equal((await snap(observer)).accent, original.accent);
    });
  
    assert.deepEqual(report.failures, [], 'failed checks');
    assert.ok(pages.every((p) => p.errors.length === 0), JSON.stringify(pages.flatMap((p) => p.errors)));
    assert.equal(report.equivalence.failures.length, 0);
  });
});
