import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Stack "Open with" submenu journeys on the production Stack popup: trusted pointer gap crossing, chooser
// availability while candidates load, stale/out-of-order responses, keyboard/Escape layering, launch capture.
// Converted from the agent-browser acceptance runner; assertions unchanged. Controlled IPC, no native picker.
useBrowser();

const menuCode = `[...document.querySelectorAll('[role="menuitem"]')]`;
const itemCode = (text) => `${menuCode}.find(e=>e.textContent.trim()===${JSON.stringify(text)})`;
const triggerCode = `${menuCode}.find(e=>e.textContent.includes('Open with'))`;
const rectCode = (code) => `(()=>{const e=${code};if(!e)return null;const r=e.getBoundingClientRect();return {x:r.x,y:r.y,width:r.width,height:r.height,right:r.right,bottom:r.bottom,visible:getComputedStyle(e).visibility!=='hidden'&&getComputedStyle(e).display!=='none'&&r.width>0&&r.height>0};})()`;
const ledgerOf = (command) => `window.openWithFixture.ledger.filter(e=>e.command===${JSON.stringify(command)})`;

async function session(page, base, { width = 1000, height = 650 } = {}) {
  const rect = (code) => page.evaluate(rectCode(code));
  const move = (x, y) => page.mouse.move(Math.round(x), Math.round(y));
  const click = async (code) => { const r = await rect(code); assert.ok(r?.visible, 'click target visible'); await page.mouse.click(r.x + r.width / 2, r.y + r.height / 2); };
  const wait = (code) => page.waitForFunction(code, undefined, { timeout: 10_000 });
  const resolveCandidates = (index, ids) => page.evaluate(`window.openWithFixture.pending[${index}].resolve(${JSON.stringify(ids)}.map(window.openWithFixture.candidate))`);
  const context = async (x = 40, y = 100, name = 'draft.txt') => {
    await page.evaluate(`document.querySelector('[data-stack-entry-path$="${name}"]').dispatchEvent(new MouseEvent('contextmenu',{bubbles:true,cancelable:true,clientX:${x},clientY:${y}}))`);
    await wait(`Boolean(${triggerCode})`);
  };
  const prepare = async () => {
    await page.setViewportSize({ width, height });
    await page.goto(base);
    await wait('Boolean(document.querySelector("[data-stack-entry-path]"))');
    await page.locator('[data-stack-entry-path]').first().dblclick();
    await wait(`Boolean(document.querySelector('[data-stack-entry-path$="draft.txt"]'))`);
  };
  return { rect, move, click, wait, resolveCandidates, context, prepare, open: () => click(triggerCode) };
}

const gapCases = [
  ['right', 1000, 650, 40, 100, false, false], ['left', 1000, 650, 999, 100, false, false],
  ['diagonal-right', 1000, 650, 40, 100, true, false], ['diagonal-left', 1000, 650, 999, 100, true, false],
  ['scrolled-parent', 1000, 450, 40, 100, true, true], ['constrained', 440, 300, 420, 250, true, false],
];

for (const [name, width, height, x, y, diagonal, scroll] of gapCases) {
  test(`trusted pointer gap crossing ${name}`, async () => {
    await withFixture('stack-open-with', `gap-${name}`, { contextOptions: { viewport: { width, height } } }, async ({ page, base }) => {
      const s = await session(page, base, { width, height });
      await s.prepare(); await s.context(x, y); await s.resolveCandidates(0, ['editor', 'other']);
      if (scroll) await page.evaluate(`document.querySelector('.context-menu-scroll').scrollTop=18`);
      const t = await s.rect(triggerCode); assert.ok(t?.visible, 'trigger rendered');
      await s.move(t.x + t.width / 2, t.y + t.height / 2);
      await s.wait(`${triggerCode}?.getAttribute('aria-expanded')==='true'`);
      await page.evaluate(`new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(resolve)))`);
      const target = await s.rect(itemCode('Choose app...')); assert.ok(target?.visible, 'chooser visible after hover');
      assert.ok(target.x >= 0 && target.y >= 0 && target.right <= width + 1 && target.bottom <= height + 1, 'chooser constrained inside client');
      const left = target.x < t.x;
      if (name === 'left' || name === 'diagonal-left') assert.ok(left, 'edge menu must open left');
      if (name === 'right' || name === 'diagonal-right') assert.ok(!left, 'roomy menu must open right');
      const endX = left ? target.right - 8 : target.x + 8;
      const startX = left ? t.x + 1 : t.right - 1;
      const startY = t.y + t.height / 2;
      const points = [[t.x + t.width / 2, startY]];
      // Traverse a neighboring parent action before reaching the gap: the real diagonal regression.
      if (diagonal) points.push([left ? t.x + t.width / 3 : t.right - t.width / 3, startY + t.height + 5]);
      points.push([startX, diagonal ? startY + t.height + 5 : startY], [(startX + endX) / 2, diagonal ? (startY + target.y + target.height / 2) / 2 : startY],
        [endX, diagonal ? target.y + target.height / 2 : startY], [target.x + target.width / 2, target.y + target.height / 2]);
      const trace = [];
      for (const [px, py] of points) {
        await page.mouse.move(px, py);
        await page.waitForTimeout(16);
        trace.push(await page.evaluate(`document.querySelector('.submenu-trigger')?.getAttribute('aria-expanded')`));
      }
      assert.ok(trace.every((state) => state === 'true'), `path retained child: ${JSON.stringify(trace)}`);
      assert.ok(await page.evaluate(`${triggerCode}?.getAttribute('aria-expanded')==='true'`), 'submenu survives gap');
      await s.move(target.x + target.width / 2, target.y + target.height / 2);
      await page.mouse.down(); await page.mouse.up();
      const evidence = await page.evaluate(`({calls:${ledgerOf('open_stack_item_with_picker')},pointer:window.openWithFixture.pointer})`);
      assert.ok(evidence.calls.length === 1 && evidence.calls[0].args.path.endsWith('draft.txt'), 'one captured-file chooser dispatch');
      assert.ok(evidence.pointer.length >= points.length && evidence.pointer.every((e) => e.trusted), 'every observed path event is trusted browser input');
    });
  });
}

for (const mode of ['loading', 'empty', 'error']) {
  test(`chooser reachable during ${mode}`, async () => {
    await withFixture('stack-open-with', `chooser-${mode}`, {}, async ({ page, base }) => {
      const s = await session(page, base);
      await s.prepare(); await s.context();
      if (mode === 'empty') await s.resolveCandidates(0, []);
      if (mode === 'error') await page.evaluate(`window.openWithFixture.pending[0].reject(new Error('Fixture lookup rejected'))`);
      await s.open();
      const chooser = await s.rect(itemCode('Choose app...')); assert.ok(chooser?.visible, 'chooser visible');
      assert.equal(await page.evaluate(`${menuCode}.some(e=>/Notepad|Visual Studio Code/.test(e.textContent))`), false, 'no invented apps');
      await s.click(itemCode('Choose app...'));
      assert.equal(await page.evaluate(`${ledgerOf('open_stack_item_with_picker')}.length`), 1, 'chooser dispatched once');
    });
  });
}

for (const mode of ['pointer', 'focus']) {
  test(`late response does not move chooser under ${mode}`, async () => {
    await withFixture('stack-open-with', `late-${mode}`, {}, async ({ page, base }) => {
      const s = await session(page, base);
      await s.prepare(); await s.context(); await s.open();
      // Measure the settled menu, not a frame of its open transform animation.
      await page.waitForTimeout(500);
      await page.evaluate(`Promise.allSettled(document.getAnimations().filter(a=>Number.isFinite(a.effect?.getComputedTiming().endTime)).map(a=>a.finished))`);
      const before = await s.rect(itemCode('Choose app...')); assert.ok(before?.visible, 'loading chooser visible');
      if (mode === 'pointer') await s.move(before.x + before.width / 2, before.y + before.height / 2);
      else await page.locator('#stack-open-with-menu [role="menuitem"]:last-child').focus();
      await page.evaluate(`window.fixtureChooser=${itemCode('Choose app...')};window.fixtureFocus=document.activeElement`);
      await s.resolveCandidates(0, ['late', 'later']);
      const after = await s.rect(itemCode('Choose app...'));
      assert.ok(Math.abs(after.x - before.x) < 1 && Math.abs(after.y - before.y) < 1, 'chooser geometry stable');
      assert.equal(await page.evaluate(`window.fixtureChooser===${itemCode('Choose app...')}`), true, 'chooser DOM identity stable');
      if (mode === 'focus') assert.equal(await page.evaluate('document.activeElement===window.fixtureFocus'), true, 'focus remains on same action');
      await page.mouse.click(before.x + before.width / 2, before.y + before.height / 2);
      assert.equal(await page.evaluate(`${ledgerOf('open_stack_item_with_picker')}.length`), 1, 'original action invoked');
    });
  });
}

test('same-file reopen rejects out-of-order response', async () => {
  await withFixture('stack-open-with', 'reopen', {}, async ({ page, base }) => {
    const s = await session(page, base);
    await s.prepare(); await s.context(); await page.keyboard.press('Escape'); await s.context();
    await s.resolveCandidates(1, ['current']); await s.resolveCandidates(0, ['retired']); await s.open();
    await s.wait(`Boolean(${itemCode('Associated current')})`);
    assert.equal(await page.evaluate(`Boolean(${itemCode('Associated retired')})`), false, 'retired result excluded');
  });
});

test('keyboard submenu navigation and layered Escape', async () => {
  await withFixture('stack-open-with', 'keyboard', {}, async ({ page, base }) => {
    const s = await session(page, base);
    await s.prepare(); await s.context(); await s.resolveCandidates(0, ['editor']);
    await page.locator('.submenu-trigger').focus(); await page.keyboard.press('ArrowRight');
    await s.wait(`document.activeElement?.closest('.context-submenu-panel')!==null`);
    await page.keyboard.press('ArrowLeft');
    assert.equal(await page.evaluate(`document.activeElement===${triggerCode}`), true, 'left returns trigger focus');
    await page.keyboard.press('ArrowRight'); await page.keyboard.press('Escape');
    assert.equal(await page.evaluate(`Boolean(${triggerCode})&&${triggerCode}.getAttribute('aria-expanded')==='false'`), true, 'Escape closes only child');
    await page.keyboard.press('Escape');
    assert.equal(await page.evaluate(`Boolean(${triggerCode})`), false, 'second Escape dismisses root');
  });
});

test('hover Escape without trigger focus closes child before parent', async () => {
  await withFixture('stack-open-with', 'hover-escape', {}, async ({ page, base }) => {
    const s = await session(page, base);
    await s.prepare(); await s.context();
    await page.locator('[role="grid"]').first().focus();
    const t = await s.rect(triggerCode); await s.move(t.x + t.width / 2, t.y + t.height / 2);
    await s.wait(`${triggerCode}?.getAttribute('aria-expanded')==='true'`);
    assert.equal(await page.evaluate(`document.activeElement?.getAttribute('role')==='grid'`), true, 'hover does not steal grid focus');
    await page.keyboard.press('Escape');
    assert.equal(await page.evaluate(`Boolean(${triggerCode})&&${triggerCode}.getAttribute('aria-expanded')==='false'`), true, 'first Escape preserves root');
    await page.keyboard.press('Escape');
    assert.equal(await page.evaluate(`Boolean(${triggerCode})`), false, 'second Escape closes root');
  });
});

test('settling over another parent action closes child', async () => {
  await withFixture('stack-open-with', 'switch-parent', {}, async ({ page, base }) => {
    const s = await session(page, base);
    await s.prepare(); await s.context();
    const t = await s.rect(triggerCode); await s.move(t.x + t.width / 2, t.y + t.height / 2);
    await s.wait(`${triggerCode}?.getAttribute('aria-expanded')==='true'`);
    const other = await s.rect(itemCode('Copy')); await s.move(other.x + other.width / 2, other.y + other.height / 2);
    await s.wait(`${triggerCode}?.getAttribute('aria-expanded')==='false'`);
  });
});

test('launch captures file, suppresses duplicate and surfaces failure without fallback', async () => {
  await withFixture('stack-open-with', 'launch', {}, async ({ page, base }) => {
    const s = await session(page, base);
    await s.prepare(); await page.evaluate('window.openWithFixture.state.deferLaunch=true');
    await s.context(); await s.resolveCandidates(0, ['editor']); await s.open(); await s.click(itemCode('Associated editor'));
    await s.context(40, 100, 'readme.md'); await s.resolveCandidates(1, ['editor']); await s.open();
    const second = await s.rect(itemCode('Associated editor')); if (second?.visible) await s.click(itemCode('Associated editor'));
    const calls = await page.evaluate(`window.openWithFixture.ledger.filter(e=>e.command==='open_stack_item_with_app')`);
    assert.ok(calls.length === 1 && calls[0].args.path.endsWith('draft.txt'), 'one launch pinned to original file');
    await page.evaluate(`window.openWithFixture.launches[0].reject(new Error('Fixture association launch failed'))`);
    await s.wait(`document.body.textContent.includes('Fixture association launch failed')`);
    assert.equal(await page.evaluate(`window.openWithFixture.ledger.some(e=>e.command==='open_stack_item_with_picker'||e.command==='open_stack_item')`), false, 'no fallback');
  });
});
