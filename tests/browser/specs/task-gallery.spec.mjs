import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Task gallery production DOM/CSS acceptance with mocked acknowledged native registrations. Converted from the
// headed agent-browser runners (review gate + bottom-bar alignment); every assertion is kept.
useBrowser();

const measurementCode = `(async()=>{const menu=document.querySelector('[role="menu"]'); if(menu) await Promise.all(menu.getAnimations().map(a=>a.finished.catch(()=>{}))); const host=document.querySelector('#surface').getBoundingClientRect(); const rect=e=>{const r=e.getBoundingClientRect(); return {left:r.left,top:r.top,right:r.right,bottom:r.bottom,width:r.width,height:r.height,inside:r.left>=host.left&&r.top>=host.top&&r.right<=host.right&&r.bottom<=host.bottom&&r.left>=0&&r.top>=0&&r.right<=innerWidth&&r.bottom<=innerHeight};}; return {host:rect(document.querySelector('#surface')),menu:menu?rect(menu):null,items:[...document.querySelectorAll('[role="menuitem"]')].map(e=>({name:e.textContent.trim(),...rect(e)})),live:[...window.galleryFixture.state.liveFrames],alert:document.querySelector('[role="alert"]')?.textContent??''};})()`;

async function prepare(page, base, width = 584, many = false) {
  await page.setViewportSize({ width, height: 328 });
  await page.goto(`${base}?surfaceOnly=1&width=${width}`);
  await page.waitForFunction('Boolean(window.galleryFixture && document.querySelector(".task-gallery-activate"))');
  await page.evaluate(`(async()=>{const f=window.galleryFixture; f.state.deferSync=false; f.state.failSync=false; f.configure(${width},600,'dark'); await f.open(true,f.manyRows.slice(0,${many ? 30 : 6})); await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));})()`);
  await page.waitForFunction('window.galleryFixture.state.liveFrames.length > 0');
}
const rightClick = async (page) => { await page.mouse.move(560, 310); await page.mouse.down({ button: 'right' }); await page.mouse.up({ button: 'right' }); };
const shot = (page, name) => page.screenshot({ path: resultsPath('task-gallery', name) });

test('review gate: pending/rejected native clear, menu containment, real-click actions, keyboard menu keys', async () => {
  await withFixture('task-gallery', 'review-gate', {}, async ({ page, base }) => {
    const results = [];
    const check = (name, pass, actual) => results.push({ name, pass: Boolean(pass), actual });
    await prepare(page, base);
    const before = await page.evaluate('window.galleryFixture.state.liveFrames.slice()');
    await page.evaluate('window.galleryFixture.state.deferSync=true');
    await rightClick(page);
    await page.waitForFunction('window.galleryFixture.pendingSync.some(p=>p.args.frames.length===0)');
    let measured = await page.evaluate(measurementCode);
    check('pending empty-sync receipt preserves acknowledged live overlays', JSON.stringify(measured.live) === JSON.stringify(before), measured);
    check('right-click menu absent until current native clear acknowledgement', measured.menu === null, measured);
    await shot(page, 'review-pending-clear.png');
    await page.evaluate(`window.galleryFixture.pendingSync.splice(0).forEach(p=>p.reject(new Error('Native thumbnail cleanup denied'))); window.galleryFixture.state.deferSync=false;`);
    measured = await page.evaluate(measurementCode);
    check('rejected clear preserves native registration truth', JSON.stringify(measured.live) === JSON.stringify(before), measured);
    check('rejected clear cannot paint context menu and exposes retry failure', !measured.menu && /(?:clear|cleanup|preview|thumbnail).*(?:retry|try again)/i.test(measured.alert), measured);
    await shot(page, 'review-rejected-clear.png');

    for (const action of ['Restore / Switch', 'Minimize']) {
      await prepare(page, base);
      await rightClick(page);
      await page.waitForSelector('[role="menu"]');
      const refresh = await page.evaluate(`(async()=>{
        const f=window.galleryFixture,menu=document.querySelector('[role="menu"]'),focus=document.activeElement,start=f.ledger.length;
        const backup=()=>['201','204'].every(hwnd=>Boolean(document.querySelector('[data-gallery-hwnd="'+hwnd+'"] .task-gallery-captured-image')));
        const beforeBackup=backup(); await f.snapshot(f.state.open.windows);
        await new Promise(r=>requestAnimationFrame(()=>requestAnimationFrame(r)));
        return {menuSurvives:document.querySelector('[role="menu"]')===menu,focusSurvives:document.activeElement===focus,
          beforeBackup,afterBackup:backup(),live:f.state.liveFrames.slice(),
          reRegistered:f.ledger.slice(start).some(e=>e.name==='sync_task_gallery_thumbnails'&&e.args.args.frames.length>0)};
      })()`);
      check(`same-session refresh preserves real right-click menu and action focus: ${action}`, refresh.menuSurvives && refresh.focusSurvives, refresh);
      check(`menu refresh keeps all native destinations cleared and genuine live-image backups visible: ${action}`,
        refresh.live.length === 0 && !refresh.reRegistered && refresh.beforeBackup && refresh.afterBackup, refresh);
      measured = await page.evaluate(measurementCode);
      const contained = measured.host.width === 584 && measured.host.height === 328 && measured.menu?.inside && measured.items.length === 2 && measured.items.every((item) => item.inside && item.width > 0 && item.height > 0);
      check(`right-click 560,310 fully contains real menu and both actions: ${action}`, contained, measured);
      await shot(page, `review-edge-${action === 'Minimize' ? 'minimize' : 'restore'}.png`);
      let dispatched = false;
      if (contained) {
        await page.getByRole('menuitem', { name: action }).click();
        dispatched = await page.evaluate(`window.galleryFixture.ledger.some(e=>e.name==='activate_task_gallery_window'&&e.args.args.hwnd==='206'&&e.args.args.minimizeIfActive===${action === 'Minimize'})`);
      }
      check(`contained ${action} is reachable by real browser click`, dispatched);
    }
    for (const width of [584, 144]) {
      for (const key of ['ContextMenu', 'Shift+F10']) {
        await prepare(page, base, width, true);
        await page.locator('[data-gallery-hwnd="201"] .task-gallery-activate').focus();
        await page.keyboard.press('End');
        await page.waitForFunction('window.galleryFixture.measure().tiles.at(-1).closeFullyWithinViewport');
        await page.keyboard.press(key);
        await page.waitForSelector('[role="menu"]');
        measured = await page.evaluate(measurementCode);
        check(`real ${key} after End contains both actions in ${width}x328 native client`, measured.host.width === width && measured.host.height === 328 && measured.menu?.inside && measured.items.length === 2 && measured.items.every((item) => item.inside), measured);
        await shot(page, `review-key-${width}-${key.replaceAll('+', '-')}.png`);
      }
    }
    assert.deepEqual(results.filter((row) => !row.pass).map((row) => row.name), []);
    assert.ok(results.length >= 12);
  });
});

test('bottom-bar alignment checks pass in the gallery fixture', async () => {
  await withFixture('task-gallery', 'bottom-bar-alignment', { contextOptions: { viewport: { width: 640, height: 600 } } }, async ({ page, base }) => {
    await page.goto(base);
    await page.waitForFunction('Boolean(window.galleryFixture && document.querySelector(".task-button"))');
    const code = readFileSync(new URL('../task-gallery/bottom-bar-alignment-checks.js', import.meta.url), 'utf8');
    const report = await page.evaluate(code);
    await shot(page, 'bottom-bar-alignment.png');
    assert.ok(report.results.length > 0);
    assert.deepEqual(report.failed.map((row) => row.name), []);
  });
});
