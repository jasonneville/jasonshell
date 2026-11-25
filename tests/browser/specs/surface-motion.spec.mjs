import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Tier 3 item 6 E2E (renderer half, real Chromium, trusted input): spring tokens resolve, enter and exit animate only
// opacity/transform, exit <= 140 ms then ack, inert while exiting, reduced motion acks at once, cancel/reshow never leave
// the panel invisible or inert. Native hide/DWM backdrops are NOT covered here (no live shell smoke).
useBrowser();

const LAYOUT = /^(width|height|min|max|top|left|right|bottom|inset|margin|padding|gap|flex|fontSize|lineHeight|border|grid)/;
const NEUTRAL = new Set(['offset', 'easing', 'composite', 'computedOffset']);
const offending = (properties) => properties.filter((name) => !NEUTRAL.has(name) && (LAYOUT.test(name) || !['opacity', 'transform'].includes(name)));

async function open(page, base, theme = 'base-dark') {
  await page.goto(`${base}index.html`);
  await page.evaluate((id) => { document.documentElement.dataset.theme = id; }, theme);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true' && window.surfaceMotionFixture !== undefined", undefined, { timeout: 30_000 });
  const missing = await page.evaluate('window.surfaceMotionFixture.missingCommands');
  assert.deepEqual(missing, [], `generated bindings lack ${missing.join(', ')}: run npm run bindings:generate`);
  return page.getByRole('dialog', { name: 'Motion panel' });
}
const acks = (page) => page.evaluate('window.surfaceMotionFixture.acks.map((a) => ({ nonce: a.nonce, at: a.at }))');
const settle = (page) => page.evaluate('Promise.all(document.getAnimations().map((a) => a.finished.catch(() => undefined)))');
const waitForAck = (page) => page.waitForFunction('window.surfaceMotionFixture.acks.length > 0', undefined, { timeout: 2000 });

test('spring tokens resolve to a linear() easing where supported', async () => {
  await withFixture('surface-motion', 'tokens', {}, async ({ page, base }) => {
    await open(page, base);
    const tokens = await page.evaluate(() => {
      const style = getComputedStyle(document.documentElement);
      const read = (name) => style.getPropertyValue(name).trim();
      return { enter: read('--js-ease-spring-enter'), settle: read('--js-ease-spring-settle'), enterMs: read('--js-duration-spring-enter'), exitMs: read('--js-duration-exit'), supportsLinear: CSS.supports('transition-timing-function', 'linear(0, 1)') };
    });
    assert.equal(tokens.supportsLinear, true, 'the test browser must support linear()');
    assert.match(tokens.enter, /^linear\(0, /);
    assert.match(tokens.settle, /^linear\(0, /);
    assert.equal(tokens.exitMs, '140ms');
    assert.ok(parseFloat(tokens.enterMs) >= 160 && parseFloat(tokens.enterMs) <= 420, tokens.enterMs);
  });
});

test('enter animates only opacity/transform and never changes the layout box', async () => {
  await withFixture('surface-motion', 'enter', {}, async ({ page, base }) => {
    const panel = await open(page, base);
    await panel.waitFor();
    const result = await page.evaluate(async () => {
      const el = document.querySelector('[role="dialog"]');
      const boxes = [];
      await window.surfaceMotionFixture.shown();
      const running = document.getAnimations().filter((a) => a.effect?.target === el);
      const properties = new Set(running.flatMap((a) => a.effect.getKeyframes().flatMap((frame) => Object.keys(frame))));
      let frames = 0;
      await new Promise((resolve) => { const tick = () => { boxes.push([el.offsetWidth, el.offsetHeight, el.offsetLeft, el.offsetTop]); frames += 1; if (frames < 20) requestAnimationFrame(tick); else resolve(); }; tick(); });
      return { properties: [...properties], boxes, count: running.length };
    });
    assert.ok(result.count > 0, 'the enter plays an animation');
    assert.deepEqual(offending(result.properties), []);
    assert.equal(new Set(result.boxes.map((box) => box.join(','))).size, 1, 'layout box constant during enter');
  });
});

test('exit: inert at once, <=140ms, only opacity/transform, one ack, input ignored while exiting', async () => {
  await withFixture('surface-motion', 'exit', {}, async ({ page, base }) => {
    await open(page, base);
    const input = page.getByRole('textbox', { name: 'Name', includeHidden: true });
    await input.focus();
    const started = await page.evaluate('window.surfaceMotionFixture.closing(21)');
    const during = await page.evaluate(() => {
      const el = document.querySelector('[role="dialog"]');
      const running = document.getAnimations().filter((a) => a.effect?.target === el);
      const properties = [...new Set(running.flatMap((a) => a.effect.getKeyframes().flatMap((frame) => Object.keys(frame))))];
      const duration = Math.max(0, ...running.map((a) => a.effect.getComputedTiming().duration));
      return { inert: el.inert, ariaHidden: el.getAttribute('aria-hidden'), properties, duration };
    });
    assert.equal(during.inert, true);
    assert.equal(during.ariaHidden, 'true');
    assert.ok(during.duration > 0 && during.duration <= 140, `exit duration ${during.duration}`);
    assert.deepEqual(offending(during.properties), []);
    // Trusted input while inert must do nothing.
    await page.keyboard.type('zzz');
    const button = page.getByRole('button', { name: /Count/, includeHidden: true });
    const box = await button.boundingBox();
    if (box) await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    await waitForAck(page);
    const [ack] = await acks(page);
    assert.equal(ack.nonce, 21);
    assert.ok(ack.at - started <= 140 + 80, `ack after ${ack.at - started} ms`);
    assert.equal(await input.inputValue(), '', 'typing during the exit is ignored');
    assert.equal(await button.textContent(), 'Count 0', 'clicks during the exit are ignored');
    await settle(page);
    assert.equal((await acks(page)).length, 1, 'exactly one ack');
  });
});

test('a stalled exit animation still acks within the 180ms budget', async () => {
  await withFixture('surface-motion', 'stalled', {}, async ({ page, base }) => {
    await open(page, base);
    const started = await page.evaluate('(async () => { const at = await window.surfaceMotionFixture.closing(31); document.getAnimations().forEach((a) => a.pause()); return at; })()');
    await waitForAck(page);
    const [ack] = await acks(page);
    assert.ok(ack.at - started < 180, `ack after ${ack.at - started} ms must beat Rust's 180ms timeout`);
  });
});

test('cancel restores an interactive, visible panel and sends no ack', async () => {
  await withFixture('surface-motion', 'cancel', {}, async ({ page, base }) => {
    await open(page, base);
    await page.evaluate('(async () => { await window.surfaceMotionFixture.closing(41); document.getAnimations().forEach((a) => a.pause()); await window.surfaceMotionFixture.cancel(41); })()');
    await page.waitForFunction("!document.querySelector('[role=dialog]').inert");
    assert.equal(await page.evaluate("getComputedStyle(document.querySelector('[role=dialog]')).opacity"), '1');
    await page.getByRole('textbox', { name: 'Name' }).fill('still works');
    await page.getByRole('button', { name: /Count/ }).click();
    assert.equal(await page.getByRole('button', { name: 'Count 1' }).count(), 1);
    assert.deepEqual(await acks(page), []);
  });
});

test('after an exit the next show leaves the panel fully visible and interactive', async () => {
  await withFixture('surface-motion', 'reshow', {}, async ({ page, base }) => {
    await open(page, base);
    await page.evaluate('window.surfaceMotionFixture.closing(51)');
    await waitForAck(page);
    await page.evaluate('window.surfaceMotionFixture.shown()');
    await settle(page);
    assert.equal(await page.evaluate("document.querySelector('[role=dialog]').inert"), false);
    assert.equal(await page.evaluate("getComputedStyle(document.querySelector('[role=dialog]')).opacity"), '1');
    await page.getByRole('button', { name: /Count/ }).click();
    assert.equal(await page.getByRole('button', { name: 'Count 1' }).count(), 1);
  });
});

test('reduced motion: no animation is played and the ack is immediate', async () => {
  await withFixture('surface-motion', 'reduced', { contextOptions: { reducedMotion: 'reduce' } }, async ({ page, base }) => {
    await open(page, base);
    const started = await page.evaluate('window.surfaceMotionFixture.closing(61)');
    const animating = await page.evaluate("document.getAnimations().filter((a) => a.effect?.target === document.querySelector('[role=dialog]')).length");
    assert.equal(animating, 0);
    await waitForAck(page);
    const [ack] = await acks(page);
    assert.ok(ack.at - started < 50, `reduced-motion ack after ${ack.at - started} ms`);
    assert.equal(await page.evaluate("getComputedStyle(document.documentElement).getPropertyValue('--js-duration-exit').trim()"), '1ms');
  });
});

test('forced colors: no animation is played and the ack is immediate', async () => {
  await withFixture('surface-motion', 'forced-colors', { contextOptions: { forcedColors: 'active' } }, async ({ page, base }) => {
    await open(page, base);
    assert.equal(await page.evaluate("matchMedia('(forced-colors: active)').matches"), true);
    const started = await page.evaluate('window.surfaceMotionFixture.closing(71)');
    const animating = await page.evaluate("document.getAnimations().filter((a) => a.effect?.target === document.querySelector('[role=dialog]')).length");
    assert.equal(animating, 0);
    await waitForAck(page);
    const [ack] = await acks(page);
    assert.ok(ack.at - started < 50, `forced-colors ack after ${ack.at - started} ms`);
  });
});

test('a panel left on screen after its ack is restored: visible, interactive, never stuck', async () => {
  await withFixture('surface-motion', 'stuck', {}, async ({ page, base }) => {
    await open(page, base);
    await page.evaluate('window.surfaceMotionFixture.closing(81)');
    await waitForAck(page);
    await page.waitForFunction("!document.querySelector('[role=dialog]').inert", undefined, { timeout: 2500 });
    assert.equal(await page.evaluate("getComputedStyle(document.querySelector('[role=dialog]')).opacity"), '1');
    await page.getByRole('button', { name: /Count/ }).click();
    assert.equal(await page.getByRole('button', { name: 'Count 1' }).count(), 1);
  });
});

test('the panel plate is present while a panel is mounted and opaque unless a backdrop is active', async () => {
  await withFixture('surface-motion', 'plate', {}, async ({ page, base }) => {
    await open(page, base);
    const read = () => page.evaluate(() => {
      const color = getComputedStyle(document.documentElement).backgroundColor;
      const alpha = color.startsWith('rgba') ? Number(color.split(',')[3].replace(')', '')) : 1;
      return { plate: document.documentElement.hasAttribute('data-shell-panel'), alpha };
    });
    const plain = await read();
    assert.equal(plain.plate, true);
    assert.equal(plain.alpha, 1, 'no backdrop: the document behind the panel is opaque');
    await page.evaluate(() => { document.documentElement.dataset.shellBackdropActive = 'mica'; });
    assert.ok((await read()).alpha < 1, 'with a backdrop the document stays clear');
    await page.evaluate(() => { document.documentElement.dataset.shellTransparency = 'reduced'; });
    assert.equal((await read()).alpha, 1, 'reduce transparency forces the opaque plate even with a backdrop');
  });
});

test('surface:shown plays one enter; a later uncover alone replays nothing; a stuck exit is restored by the next shown', async () => {
  await withFixture('surface-motion', 'shown', {}, async ({ page, base }) => {
    await open(page, base);
    const target = "document.querySelector('[role=dialog]')";
    const running = () => page.evaluate(`document.getAnimations().filter((a) => a.effect?.target === ${target}).length`);
    await settle(page);
    await page.evaluate('window.surfaceMotionFixture.shown()');
    assert.equal(await running(), 1, 'one show plays exactly one enter');
    await settle(page);
    await page.evaluate('window.surfaceMotionFixture.uncover()');
    assert.equal(await running(), 0, 'after the first surface:shown, visibility alone is not a show');
    // An exit that native never completed: the next show restores the panel from any phase.
    await page.evaluate('(async () => { await window.surfaceMotionFixture.closing(91); document.getAnimations().forEach((a) => a.pause()); await window.surfaceMotionFixture.shown(); })()');
    await page.waitForFunction(`!${target}.inert`, undefined, { timeout: 2000 });
    await settle(page); // the restoring show also plays its enter: opacity is 1 once it ends
    assert.equal(await page.evaluate(`getComputedStyle(${target}).opacity`), '1');
    await page.getByRole('button', { name: /Count/ }).click();
    assert.equal(await page.getByRole('button', { name: 'Count 1' }).count(), 1);
  });
});
