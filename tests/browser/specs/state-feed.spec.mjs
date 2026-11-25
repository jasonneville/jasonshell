import assert from 'node:assert/strict';
import test from 'node:test';
import { useBrowser, withFixture } from '../support/harness.mjs';

// The production state-feed store against the REAL @tauri-apps/api Channel in a real browser (tests/browser/state-feed):
// first snapshot without any event, ordered latest-wins updates, stale/duplicate frames dropped, remount with a newer
// owner, and server-side close.
useBrowser();

const text = (page, name) => page.getByLabel(name).textContent();

test('shows the current state from the first frame, follows updates in order and drops stale frames', async () => {
  await withFixture('state-feed', 'ordered-updates', {}, async ({ page, base }) => {
    await page.goto(`${base}index.html`);
    await page.waitForFunction("document.querySelector('[aria-label=volume]').textContent === '40'");
    assert.equal(await text(page, 'status'), 'live');
    assert.equal(await text(page, 'stale'), 'fresh');
    await page.evaluate("for (const v of [41, 42, 43]) window.feed.publish('audio', { masterVolumePercent: v })");
    await page.waitForFunction("document.querySelector('[aria-label=volume]').textContent === '43'");
    const key = await page.evaluate("window.feed.position('audio')");
    await page.evaluate(`window.feed.pushRaw('audio', { kind: 'snapshot', epoch: ${key.epoch}, version: ${key.version - 1}, payload: { masterVolumePercent: 1 } }, 'audio-panel')`);
    await page.evaluate(`window.feed.pushRaw('audio', { kind: 'snapshot', epoch: ${key.epoch}, version: ${key.version}, payload: { masterVolumePercent: 2 } }, 'audio-panel')`);
    await page.evaluate("new Promise((resolve) => setTimeout(resolve, 50))");
    assert.equal(await text(page, 'volume'), '43');
    const acks = await page.evaluate("window.feed.ackCalls.map((call) => call.version)");
    assert.deepEqual([...acks].sort((a, b) => a - b), acks, 'acks never go backwards');
    assert.equal(await page.evaluate("window.mockIpcCalls.filter((c) => !['subscribe_state','ack_state','unsubscribe_state'].includes(c.command)).length"), 0, 'no command other than the feed');
  });
});

test('releasing unsubscribes with the owner; following again resubscribes with a newer owner and shows what changed meanwhile', async () => {
  await withFixture('state-feed', 'remount', {}, async ({ page, base }) => {
    await page.goto(`${base}index.html`);
    await page.waitForFunction("document.querySelector('[aria-label=volume]').textContent === '40'");
    const firstOwner = await page.evaluate("window.feed.owner('audio', 'audio-panel')");
    await page.getByRole('button', { name: 'Stop following' }).click();
    await page.waitForFunction("window.feed.subscribers('audio').length === 0");
    assert.equal(await text(page, 'status'), 'idle');
    assert.equal(await text(page, 'stale'), 'stale');
    await page.evaluate("window.feed.publish('audio', { masterVolumePercent: 70 })");
    await page.getByRole('button', { name: 'Follow' }).click();
    await page.waitForFunction("document.querySelector('[aria-label=volume]').textContent === '70'");
    assert.equal(await text(page, 'stale'), 'fresh');
    assert.ok((await page.evaluate("window.feed.owner('audio', 'audio-panel')")) > firstOwner);
  });
});

test('a server close(shutdown) ends the feed with the last value kept stale and no resubscribe; an error frame keeps the value', async () => {
  await withFixture('state-feed', 'close-and-error', {}, async ({ page, base }) => {
    await page.goto(`${base}index.html`);
    await page.waitForFunction("document.querySelector('[aria-label=status]').textContent === 'live'");
    await page.evaluate("window.feed.fail('audio', 'unavailable')");
    await page.waitForFunction("document.querySelector('[aria-label=error]').textContent === 'unavailable'");
    assert.equal(await text(page, 'volume'), '40');
    assert.equal(await text(page, 'stale'), 'stale');
    await page.evaluate("window.feed.fail('audio', null); window.feed.publish('audio', { masterVolumePercent: 41 })");
    await page.waitForFunction("document.querySelector('[aria-label=error]').textContent === 'none'");
    await page.evaluate("window.feed.close('audio', 'shutdown')");
    await page.waitForFunction("document.querySelector('[aria-label=status]').textContent === 'closed'");
    await page.evaluate("new Promise((resolve) => setTimeout(resolve, 400))");
    assert.equal(await page.evaluate("window.feed.subscribeCalls.length"), 1);
    assert.equal(await text(page, 'volume'), '41');
  });
});
