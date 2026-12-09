import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// Island Media tab "A2 Scrub Preview" in real Chromium: the PRODUCTION IslandPanelSurface behind the real @tauri-apps/api transport
// (fixture tests/browser/island-panel). The spec pushes `media` frames with the new fields (positionMs, durationMs,
// positionUpdatedAtMs, canSeek, volume) through `window.fixture.publishMedia` and reads the recorded commands from `fixture.calls`
// (`media_seek { positionMs }`, `media_set_volume { percent }`, `media_set_mute { muted }`).
// Hooks the implementation must expose: data-testid="island-waveform" with 48 <i data-tint="played|preview|back|">; role=slider
// "Seek" / "Volume"; tooltips data-testid="island-seek-tip" / "island-volume-tip" with data-visible="true|false";
// data-testid="island-elapsed"; a button named "Duration m:ss, show remaining" / "Remaining m:ss, show duration"; "Mute"/"Unmute".
useBrowser();

const PANEL = 'island-panel';
const VIEWPORT = { contextOptions: { viewport: { width: 380, height: 600 } } };
const DURATION = 225_000;
// Polled through page.evaluate (CDP): the fixture CSP blocks string eval inside waitForFunction.
const until = async (page, expression) => { const end = Date.now() + 5000; for (;;) { if (await page.evaluate(expression)) return; if (Date.now() > end) throw new Error('timeout: ' + expression); await new Promise((resolve) => setTimeout(resolve, 50)); } };
const calls = (page, command) => page.evaluate((name) => window.fixture.calls(name).map((call) => call.args), command);
const frame = (over = {}) => ({
  session: {
    appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'paused',
    canPlayPause: true, canNext: true, canPrevious: true, appIconUrl: '', artUrl: '', artPalette: null,
    positionMs: 112_500, durationMs: DURATION, positionUpdatedAtMs: Date.now(), canSeek: true, volume: { percent: 67, muted: false }, ...over
  }
});
async function openPanel(page, base, over = {}) {
  await page.goto(`${base}?paused=1`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
  await page.evaluate((value) => window.fixture.publishMedia(value), frame({ positionUpdatedAtMs: Date.now(), ...over }));
  await page.getByRole('slider', { name: 'Seek' }).waitFor();
  await page.evaluate(() => Promise.all(document.getAnimations().map((animation) => animation.finished.catch(() => undefined))));
}
const seek = (page) => page.getByRole('slider', { name: 'Seek' });
const volume = (page) => page.getByRole('slider', { name: 'Volume' });
const tints = (page) => page.evaluate(() => Array.from(document.querySelectorAll('[data-testid="island-waveform"] i')).map((bar) => bar.getAttribute('data-tint')));
const tip = async (page, id) => page.evaluate((testid) => {
  const node = document.querySelector(`[data-testid="${testid}"]`);
  return node ? { visible: node.getAttribute('data-visible') === 'true', text: node.textContent.trim() } : null;
}, id);
const pointAt = async (locator, fraction) => {
  const box = await locator.boundingBox();
  assert.ok(box, 'slider has a box');
  return { x: box.x + box.width * fraction, y: box.y + box.height / 2, width: box.width };
};
const shot = async (page, name) => {
  mkdirSync(resultsPath('island-media-scrub'), { recursive: true });
  await page.screenshot({ path: resultsPath('island-media-scrub', `${name}.png`) });
};

test('scrub: the wave has 48 aria-hidden bars; played bars follow the playhead', async () => {
  await withFixture(PANEL, 'wave', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    const list = await tints(page);
    assert.equal(list.length, 48);
    assert.equal(await page.getByTestId('island-waveform').getAttribute('aria-hidden'), 'true');
    assert.deepEqual(list, list.map((_, index) => (index < 24 ? 'played' : '')), 'playhead at 50%');
    await publishAt(page, 25_000);
    await until(page, "document.querySelectorAll('[data-testid=\"island-waveform\"] i[data-tint=\"played\"]').length === 5");
  });
});
const publishAt = (page, positionMs) => page.evaluate((value) => window.fixture.publishMedia(value), frame({ positionMs, positionUpdatedAtMs: Date.now() }));

test('scrub: hovering forward paints preview bars, backward paints back bars, leaving clears them', async () => {
  await withFixture(PANEL, 'hover-tint', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    const forward = await pointAt(seek(page), 0.75);
    await page.mouse.move(forward.x, forward.y);
    await until(page, "document.querySelector('[data-testid=\"island-seek-tip\"]')?.getAttribute('data-visible') === 'true'");
    let list = await tints(page);
    const preview = list.filter((tint) => tint === 'preview').length;
    assert.ok(preview >= 10 && preview <= 14, `~12 preview bars (got ${preview})`);
    assert.equal(list.indexOf('preview'), 24);
    assert.equal(list.includes('back'), false);
    assert.match((await tip(page, 'island-seek-tip')).text, /^2:4\d$/);
    await shot(page, 'hover-forward');
    const backward = await pointAt(seek(page), 0.25);
    await page.mouse.move(backward.x, backward.y);
    await until(page, "document.querySelectorAll('[data-testid=\"island-waveform\"] i[data-tint=\"back\"]').length > 0");
    list = await tints(page);
    assert.equal(list.includes('preview'), false);
    const back = list.filter((tint) => tint === 'back').length;
    assert.ok(back >= 10 && back <= 14, `~12 back bars (got ${back})`);
    await shot(page, 'hover-back');
    await page.mouse.move(5, 5);
    await until(page, "!document.querySelector('[data-testid=\"island-waveform\"] i[data-tint=\"preview\"], [data-testid=\"island-waveform\"] i[data-tint=\"back\"]')");
    assert.equal((await tip(page, 'island-seek-tip')).visible, false);
    assert.equal((await calls(page, 'media_seek')).length, 0, 'hover never seeks');
  });
});

test('scrub: drag previews the target, commits exactly one media_seek on release', async () => {
  await withFixture(PANEL, 'drag-seek', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    const start = await pointAt(seek(page), 0.5);
    const end = await pointAt(seek(page), 0.8);
    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    await page.mouse.move(end.x, end.y, { steps: 6 });
    await until(page, "document.querySelector('[data-testid=\"island-seek-tip\"]')?.getAttribute('data-visible') === 'true'");
    assert.equal((await calls(page, 'media_seek')).length, 0, 'nothing committed mid-drag');
    const elapsed = await page.getByTestId('island-elapsed').textContent();
    assert.match(elapsed.trim(), /^(2:5\d|3:0\d)$/, `elapsed follows the drag (${elapsed})`);
    assert.equal(Number(await seek(page).getAttribute('aria-valuenow')) >= 78 && Number(await seek(page).getAttribute('aria-valuenow')) <= 82, true);
    await shot(page, 'dragging');
    await page.mouse.up();
    await until(page, "window.fixture.calls('media_seek').length === 1");
    const [{ positionMs }] = await calls(page, 'media_seek');
    assert.ok(Math.abs(positionMs - 0.8 * DURATION) < 4000, `committed ${positionMs}`);
    assert.equal((await calls(page, 'media_seek')).length, 1);
    assert.equal((await tip(page, 'island-seek-tip')).visible, false);
  });
});

test('scrub: the wave holds still while dragging', async () => {
  await withFixture(PANEL, 'drag-still', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base, { status: 'playing' });
    await until(page, "window.fixture.subscribers('audio-peak') === 1");
    const heights = () => page.evaluate(() => Array.from(document.querySelectorAll('[data-testid="island-waveform"] i')).map((bar) => bar.style.transform));
    for (const peak of [0.2, 0.9, 0.5, 0.8]) await page.evaluate((value) => window.fixture.publishPeak(value), peak);
    const start = await pointAt(seek(page), 0.5);
    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    const held = await heights();
    for (const peak of [1, 0.1, 1, 0.1]) await page.evaluate((value) => window.fixture.publishPeak(value), peak);
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 250)));
    assert.deepEqual(await heights(), held);
    await page.mouse.up();
    for (const peak of [0.05, 0.05]) await page.evaluate((value) => window.fixture.publishPeak(value), peak);
    await until(page, `JSON.stringify(Array.from(document.querySelectorAll('[data-testid="island-waveform"] i')).map((b) => b.style.transform)) !== ${JSON.stringify(JSON.stringify(held))}`);
  });
});

test('scrub: keyboard seeks commit one command per key', async () => {
  await withFixture(PANEL, 'keys', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    await seek(page).focus();
    await page.keyboard.press('ArrowRight');
    await until(page, "window.fixture.calls('media_seek').length === 1");
    await page.keyboard.press('PageDown');
    await until(page, "window.fixture.calls('media_seek').length === 2");
    await page.keyboard.press('Home');
    await until(page, "window.fixture.calls('media_seek').length === 3");
    const seeks = (await calls(page, 'media_seek')).map((entry) => entry.positionMs);
    assert.ok(Math.abs(seeks[0] - 117_500) < 800, `ArrowRight +5s (${seeks[0]})`);
    assert.ok(seeks[1] < seeks[0] - 25_000 && seeks[1] > seeks[0] - 35_000, `PageDown ~-30s (${seeks[1]})`);
    assert.equal(seeks[2], 0);
  });
});

test('scrub: the right-hand time toggles duration and remaining and elapsed ticks while playing', async () => {
  await withFixture(PANEL, 'times', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base, { status: 'playing', positionMs: 83_000 });
    await page.getByRole('button', { name: 'Duration 3:45, show remaining' }).waitFor();
    const before = (await page.getByTestId('island-elapsed').textContent()).trim();
    assert.equal(before, '1:23');
    await until(page, "document.querySelector('[data-testid=\"island-elapsed\"]').textContent.trim() !== '1:23'");
    await page.getByRole('button', { name: /^Duration 3:45/ }).click();
    const remaining = page.getByRole('button', { name: /^Remaining \d+:\d\d, show duration$/ });
    await remaining.waitFor();
    assert.match((await remaining.textContent()).trim(), /^-2:\d\d$/);
    await shot(page, 'remaining');
    await remaining.click();
    await page.getByRole('button', { name: /^Duration 3:45, show remaining$/ }).waitFor();
  });
});

test('scrub: paused elapsed stays frozen', async () => {
  await withFixture(PANEL, 'frozen', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base, { positionMs: 83_000 });
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 1300)));
    assert.equal((await page.getByTestId('island-elapsed').textContent()).trim(), '1:23');
  });
});

test('scrub: live stream (isLive) shows LIVE and a disabled, unfocusable seek; unseekable source explains itself', async () => {
  await withFixture(PANEL, 'live-noseek', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base, { durationMs: null, positionMs: null, positionUpdatedAtMs: null, canSeek: false, isLive: true });
    assert.equal(await page.getByText('LIVE', { exact: true }).isVisible(), true);
    assert.equal(await page.getByTestId('island-elapsed').isVisible().catch(() => false), false);
    assert.equal(await seek(page).getAttribute('aria-disabled'), 'true');
    assert.equal(await seek(page).getAttribute('tabindex'), '-1');
    await page.evaluate((value) => window.fixture.publishMedia(value), frame({ canSeek: false, positionUpdatedAtMs: Date.now() }));
    await until(page, "document.querySelector('[role=\"slider\"][aria-label=\"Seek\"]').getAttribute('aria-valuetext')?.includes('1:52')");
    assert.equal(await page.getByText('LIVE', { exact: true }).isVisible().catch(() => false), false);
    const point = await pointAt(seek(page), 0.5);
    await page.mouse.move(point.x, point.y);
    await until(page, "document.querySelector('[data-testid=\"island-seek-tip\"]')?.getAttribute('data-visible') === 'true'");
    assert.equal((await tip(page, 'island-seek-tip')).text, 'Spotify does not support seeking');
    await page.mouse.down(); await page.mouse.up();
    assert.equal((await calls(page, 'media_seek')).length, 0);
    assert.equal((await tints(page)).includes('preview'), false);
  });
});

test('scrub: no timeline and not live is a plain disabled seek (no LIVE, no times, explains on hover)', async () => {
  await withFixture(PANEL, 'no-timeline', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base, { durationMs: null, positionMs: null, positionUpdatedAtMs: null, canSeek: false, isLive: false });
    assert.equal(await page.getByText('LIVE', { exact: true }).isVisible().catch(() => false), false);
    assert.equal(await page.getByTestId('island-elapsed').isVisible().catch(() => false), false);
    assert.equal(await page.getByRole('button', { name: /^(Duration|Remaining)/ }).count(), 0);
    assert.equal(await seek(page).getAttribute('aria-disabled'), 'true');
    assert.equal(await seek(page).getAttribute('aria-valuetext'), 'Seeking unavailable');
    const point = await pointAt(seek(page), 0.5);
    await page.mouse.move(point.x, point.y);
    await until(page, "document.querySelector('[data-testid=\"island-seek-tip\"]')?.getAttribute('data-visible') === 'true'");
    assert.equal((await tip(page, 'island-seek-tip')).text, 'Spotify does not support seeking');
    await page.mouse.down(); await page.mouse.up();
    assert.equal((await calls(page, 'media_seek')).length, 0);
    assert.equal((await tints(page)).every((tint) => tint === 'played'), true);
  });
});

test('scrub: the source losing seeking mid-drag releases the drag and sends no seek', async () => {
  await withFixture(PANEL, 'lost-seek', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    const start = await pointAt(seek(page), 0.5);
    const end = await pointAt(seek(page), 0.8);
    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    await page.mouse.move(end.x, end.y, { steps: 4 });
    await until(page, "document.querySelector('[data-testid=\"island-waveform\"] i[data-tint=\"preview\"]') !== null");
    await page.evaluate((value) => window.fixture.publishMedia(value), frame({ canSeek: false, positionUpdatedAtMs: Date.now() }));
    await until(page, "document.querySelector('[role=\"slider\"][aria-label=\"Seek\"]').getAttribute('aria-disabled') === 'true'");
    await until(page, "document.querySelector('[data-testid=\"island-waveform\"] i[data-tint=\"preview\"]') === null");
    assert.equal((await tip(page, 'island-seek-tip')).visible, false);
    await page.mouse.up();
    assert.equal((await calls(page, 'media_seek')).length, 0);
  });
});

test('scrub: the window losing focus mid-drag ends the volume drag and the row follows the feed again', async () => {
  await withFixture(PANEL, 'blur-volume', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    const start = await pointAt(volume(page), 0.2);
    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    await until(page, "document.querySelector('[data-testid=\"island-volume-tip\"]')?.getAttribute('data-visible') === 'true'");
    await page.evaluate(() => window.dispatchEvent(new Event('blur')));
    await until(page, "document.querySelector('[data-testid=\"island-volume-tip\"]').getAttribute('data-visible') === 'false'");
    await page.evaluate((value) => window.fixture.publishMedia(value), frame({ volume: { percent: 10, muted: false }, positionUpdatedAtMs: Date.now() }));
    await until(page, "document.querySelector('[role=\"slider\"][aria-label=\"Volume\"]').getAttribute('aria-valuenow') === '10'");
    await page.mouse.up();
  });
});

test('scrub: the ambient wave spans the full panel width at every size while the seek column stays capped', async () => {
  for (const [name, width, height] of [['default', 380, 600], ['wide', 900, 700], ['xwide', 1300, 800]]) {
    await withFixture(PANEL, `wave-width-${name}`, { contextOptions: { viewport: { width: 380, height: 600 } } }, async ({ page, base }) => {
      await openPanel(page, base);
      await page.setViewportSize({ width, height });
      await until(page, `window.innerWidth === ${width}`);
      await page.evaluate(() => Promise.all(document.getAnimations().map((animation) => animation.finished.catch(() => undefined))));
      const geometry = await page.evaluate(() => {
        const box = (element) => { const r = element.getBoundingClientRect(); return { left: r.left, right: r.right, width: r.width }; };
        const dialog = document.querySelector('[role="dialog"]');
        return {
          panel: box(dialog),
          wave: box(document.querySelector('[data-testid="island-waveform"]')),
          seek: box(document.querySelector('[role="slider"][aria-label="Seek"]')),
          volume: box(document.querySelector('[role="slider"][aria-label="Volume"]')),
          column: parseFloat(getComputedStyle(document.documentElement).fontSize) * 26
        };
      });
      const label = `${name} ${width}px`;
      assert.ok(Math.abs(geometry.wave.left - geometry.panel.left) <= 1, `${label}: wave left ${geometry.wave.left} vs panel ${geometry.panel.left}`);
      assert.ok(Math.abs(geometry.wave.right - geometry.panel.right) <= 1, `${label}: wave right ${geometry.wave.right} vs panel ${geometry.panel.right}`);
      assert.ok(Math.abs((geometry.wave.left + geometry.wave.right) / 2 - (geometry.panel.left + geometry.panel.right) / 2) <= 1, `${label}: wave is centred`);
      assert.ok(geometry.seek.width <= geometry.column + 0.5, `${label}: seek slider stays in the 26rem column (${geometry.seek.width} <= ${geometry.column})`);
      assert.ok(geometry.volume.width <= geometry.column + 0.5, `${label}: volume slider stays in the column`);
      if (width > 700) assert.ok(geometry.wave.width > geometry.seek.width + 100, `${label}: wave is wider than the seek column`);
      await shot(page, `wave-width-${name}`);
    });
  }
});

test('scrub: volume row has mute + slider and NO percent label; the percent is only the tooltip while in use', async () => {
  await withFixture(PANEL, 'volume', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    await page.getByRole('button', { name: 'Mute' }).waitFor();
    const percentLabels = () => page.evaluate(() => {
      const row = document.querySelector('[role="slider"][aria-label="Volume"]').closest('div').parentElement;
      const visible = (node) => { const r = node.getBoundingClientRect(); const s = getComputedStyle(node); return r.width > 0 && r.height > 0 && s.visibility !== 'hidden' && s.display !== 'none' && Number(s.opacity) > 0.05; };
      const found = [];
      const walk = (node) => {
        if (node.getAttribute('data-testid') === 'island-volume-tip') return;
        const own = Array.from(node.childNodes).filter((child) => child.nodeType === 3).map((child) => child.textContent).join('').trim();
        if (/\d\s*%/.test(own) && visible(node)) found.push(own);
        Array.from(node.children).forEach(walk);
      };
      walk(row);
      return found;
    });
    assert.deepEqual(await percentLabels(), [], 'no percent label at rest');
    assert.equal((await tip(page, 'island-volume-tip')).visible, false);
    const start = await pointAt(volume(page), 0.2);
    const end = await pointAt(volume(page), 0.5);
    await page.mouse.move(start.x, start.y);
    await page.mouse.down();
    await page.mouse.move(end.x, end.y, { steps: 5 });
    await until(page, "window.fixture.calls('media_set_volume').length >= 2");
    const live = await tip(page, 'island-volume-tip');
    assert.equal(live.visible, true);
    assert.equal(live.text, `${await volume(page).getAttribute('aria-valuenow')}%`);
    assert.deepEqual(await percentLabels(), [], 'no percent label while dragging');
    await shot(page, 'volume-drag');
    await page.mouse.up();
    await until(page, "document.querySelector('[data-testid=\"island-volume-tip\"]').getAttribute('data-visible') === 'false'");
    const percents = (await calls(page, 'media_set_volume')).map((entry) => entry.percent);
    assert.ok(percents.every((value) => Number.isInteger(value) && value >= 0 && value <= 100), `percents ${percents}`);
    assert.ok(Math.abs(percents.at(-1) - 50) <= 3, `last ${percents.at(-1)}`);
    assert.deepEqual(await percentLabels(), [], 'no percent label after release');
  });
});

test('scrub: volume keys and wheel step the tooltip, which hides after ~0.9 s', async () => {
  await withFixture(PANEL, 'volume-keys', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    await volume(page).focus();
    await page.keyboard.press('ArrowRight');
    await until(page, "window.fixture.calls('media_set_volume').length === 1");
    assert.deepEqual((await calls(page, 'media_set_volume'))[0], { percent: 72 });
    assert.deepEqual(await tip(page, 'island-volume-tip'), { visible: true, text: '72%' });
    await until(page, "document.querySelector('[data-testid=\"island-volume-tip\"]').getAttribute('data-visible') === 'false'");
    const point = await pointAt(volume(page), 0.5);
    await page.mouse.move(point.x, point.y);
    await page.mouse.wheel(0, -100);
    await until(page, "window.fixture.calls('media_set_volume').length === 2");
    const second = (await calls(page, 'media_set_volume'))[1].percent;
    assert.equal(second, 72, 'wheel acts on the committed feed value (67 + 5)');
    assert.equal((await tip(page, 'island-volume-tip')).visible, true);
    await page.keyboard.press('End');
    await until(page, "window.fixture.calls('media_set_volume').at(-1).args.percent === 100");
  });
});

test('scrub: the mute button sends media_set_mute and mirrors the muted state from the feed', async () => {
  await withFixture(PANEL, 'mute', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base);
    await page.getByRole('button', { name: 'Mute' }).click();
    await until(page, "window.fixture.calls('media_set_mute').length === 1");
    assert.deepEqual((await calls(page, 'media_set_mute'))[0], { muted: true });
    await page.evaluate((value) => window.fixture.publishMedia(value), frame({ volume: { percent: 67, muted: true }, positionUpdatedAtMs: Date.now() }));
    const unmute = page.getByRole('button', { name: 'Unmute' });
    await unmute.waitFor();
    assert.equal(await unmute.getAttribute('aria-pressed'), 'true');
    assert.equal(await volume(page).getAttribute('aria-valuetext'), 'Muted (67%)');
    await unmute.click();
    await until(page, "window.fixture.calls('media_set_mute').length === 2");
    assert.deepEqual((await calls(page, 'media_set_mute'))[1], { muted: false });
    await shot(page, 'muted');
  });
});

test('scrub: paused wave settles toward a low line instead of freezing', async () => {
  await withFixture(PANEL, 'settle', VIEWPORT, async ({ page, base }) => {
    await openPanel(page, base, { status: 'playing' });
    await until(page, "window.fixture.subscribers('audio-peak') === 1");
    for (const peak of [0.1, 1, 1, 1, 1, 1]) await page.evaluate((value) => window.fixture.publishPeak(value), peak);
    const last = () => page.evaluate(() => { const bars = document.querySelectorAll('[data-testid="island-waveform"] i'); const m = /scaleY\(([^)]+)\)/.exec(bars[bars.length - 1].style.transform); return m ? Number(m[1]) : NaN; });
    await until(page, "(() => { const b = document.querySelectorAll('[data-testid=\"island-waveform\"] i'); return Number(/scaleY\\(([^)]+)\\)/.exec(b[b.length - 1].style.transform)?.[1]) > 0.6; })()");
    await page.evaluate((value) => window.fixture.publishMedia(value), frame({ status: 'paused', positionUpdatedAtMs: Date.now() }));
    await until(page, "(() => { const b = document.querySelectorAll('[data-testid=\"island-waveform\"] i'); return Number(/scaleY\\(([^)]+)\\)/.exec(b[b.length - 1].style.transform)?.[1]) < 0.25; })()");
    assert.ok((await last()) >= 0.16 - 1e-6);
  });
});

test('scrub: reduced motion keeps the paused wave still', async () => {
  await withFixture(PANEL, 'reduced', { contextOptions: { viewport: { width: 380, height: 600 }, reducedMotion: 'reduce' } }, async ({ page, base }) => {
    await openPanel(page, base, { status: 'playing' });
    const before = await page.evaluate(() => Array.from(document.querySelectorAll('[data-testid="island-waveform"] i')).map((bar) => bar.style.transform).join('|'));
    await page.evaluate((value) => window.fixture.publishMedia(value), frame({ status: 'paused', positionUpdatedAtMs: Date.now() }));
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 600)));
    const after = await page.evaluate(() => Array.from(document.querySelectorAll('[data-testid="island-waveform"] i')).map((bar) => bar.style.transform).join('|'));
    assert.equal(after, before);
    assert.equal((await tints(page)).length, 48);
  });
});
