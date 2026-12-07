import assert from 'node:assert/strict';
import { mkdirSync, readFileSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// The `network-card` window: the PRODUCTION NetworkCardSurface in real Chromium at the window's real size (316x360 logical: a
// 300px card plus its shadow inset). Visual contract: a transparent window with ONE opaque ~300px panel inside it, nothing
// clipped, no horizontal overflow even with the longest values Rust accepts, readable in light and dark themes, fade-in only,
// hoverable content (the pointer may enter the card; it reports enter/leave to the top bar and fits its window to the visible card),
// aria-hidden and never focusable, and no IPC besides the readiness handshake, `fit_network_card` and the hover relay.
useBrowser();

const NAME = 'network-card';
const SIZE = { width: 316, height: 360 };
const open = async (page, base, query = '') => {
  await page.goto(`${base}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
};
const until = (page, expression) => page.waitForFunction(expression, undefined, { timeout: 5000 });
const show = (page, card) => page.evaluate((value) => window.fixture.show(value), card);
const root = (page) => page.getByTestId('network-card');
const panel = (page) => page.getByTestId('network-card-panel');
const shot = async (page, name) => {
  mkdirSync(resultsPath(NAME), { recursive: true });
  await page.screenshot({ path: resultsPath(NAME, `${name}.png`), omitBackground: true });
};
const WIFI = {
  kind: 'wifi', signalBars: 3, title: 'Home-5G', subtitle: 'Connected · 26 m',
  chip: { tone: 'neutral', text: 'WPA3', shield: true },
  rows: [
    { label: 'Band / ch', value: '5 GHz · 44' }, { label: 'Standard', value: 'Wi-Fi 6' }, { label: 'Link speed', value: '866 Mbps' },
    { label: 'IPv4', value: '192.168.1.23/24' }, { label: 'IPv6', value: '2001:db8:85a3:8d3:1319:8a2e:370:7348' }, { label: 'Gateway', value: '192.168.1.1' },
    { label: 'DNS', value: '1.1.1.1, 8.8.8.8' }, { label: 'Adapter', value: 'Intel(R) Wi-Fi 6 AX201 160MHz' }
  ]
};
const OFFLINE = {
  kind: 'offline', signalBars: null, title: 'Offline', subtitle: 'No connection', chip: null,
  rows: [{ label: 'Last network', value: 'Home-5G' }, { label: 'Disconnected', value: '26 m ago' }, { label: 'Wi-Fi', value: 'Not connected' }, { label: 'Ethernet', value: 'No adapter' }]
};
const ETHERNET = {
  kind: 'ethernet', signalBars: null, title: 'Ethernet 2', subtitle: 'Connected', chip: { tone: 'ok', text: 'Online', shield: false },
  rows: [{ label: 'Link speed', value: '1 Gbps' }, { label: 'IPv4', value: '10.0.0.7/24' }, { label: 'Gateway', value: '10.0.0.1' }, { label: 'DNS', value: '10.0.0.1' }, { label: 'Adapter', value: 'Realtek PCIe GbE' }]
};
const LONGEST = {
  kind: 'wifi', signalBars: 2, title: 'W'.repeat(96), subtitle: 'S'.repeat(96), chip: { tone: 'warn', text: 'X'.repeat(32), shield: false },
  rows: Array.from({ length: 8 }, (_, i) => ({ label: `L`.repeat(i % 2 ? 32 : 6), value: i % 2 ? 'v'.repeat(128) : 'unbroken-value-without-spaces-'.repeat(4) }))
};
const FACTS = `(() => {
  const panel = document.querySelector('[data-testid="network-card-panel"]');
  const rect = panel.getBoundingClientRect();
  const alpha = (value) => { const m = value.match(/^(?:rgba?|color)[(]([^)]+)[)]/); if (!m) return 1; const p = m[1].split(/[ ,/]+/).filter(Boolean).map((x) => Number(x)).filter((x) => !Number.isNaN(x)); const hasSlash = m[1].includes('/'); if (hasSlash) return p[p.length - 1]; return value.startsWith('rgba') && p.length > 3 ? p[3] : 1; };
  const bodyStyle = getComputedStyle(document.body);
  const leaves = [...panel.querySelectorAll('*')].filter((el) => el.children.length === 0);
  const spill = leaves.filter((el) => { const r = el.getBoundingClientRect(); return r.right > rect.right + 0.5 || r.left < rect.left - 0.5 || r.bottom > rect.bottom + 0.5; }).length;
  return {
    left: rect.left, right: rect.right, top: rect.top, bottom: rect.bottom, width: rect.width,
    panelAlpha: alpha(getComputedStyle(panel).backgroundColor),
    htmlAlpha: alpha(getComputedStyle(document.documentElement).backgroundColor),
    bodyAlpha: alpha(bodyStyle.backgroundColor),
    scrollW: panel.scrollWidth, clientW: panel.clientWidth,
    docScrollW: document.documentElement.scrollWidth, docScrollH: document.documentElement.scrollHeight,
    spill, vw: innerWidth, vh: innerHeight
  };
})()`;

test('a Wi-Fi card is one opaque ~300px panel inside the 316x360 window on a transparent page, with every row visible', async () => {
  await withFixture(NAME, 'wifi', { contextOptions: { viewport: SIZE } }, async ({ page, base }) => {
    await open(page, base);
    assert.equal(await panel(page).count(), 0, 'nothing painted before the first open event');
    await show(page, WIFI);
    await panel(page).waitFor({ state: 'visible' });
    await page.getByTestId('network-card-title').getByText('Home-5G').waitFor();
    const facts = await page.evaluate(FACTS);
    assert.ok(facts.width >= 290 && facts.width <= 310, `panel width ${facts.width}`);
    assert.ok(facts.left >= 0 && facts.right <= facts.vw && facts.top >= 0 && facts.bottom <= facts.vh, `panel inside the window ${JSON.stringify(facts)}`);
    assert.equal(facts.panelAlpha, 1, 'opaque panel');
    assert.equal(facts.htmlAlpha, 0, 'transparent html');
    assert.equal(facts.bodyAlpha, 0, 'transparent body');
    assert.ok(facts.docScrollW <= facts.vw && facts.docScrollH <= facts.vh, 'the document never scrolls');
    assert.equal(facts.spill, 0);
    assert.equal(await page.locator('[data-testid="network-card"] dt').count(), 8);
    for (const row of WIFI.rows) assert.equal(await page.locator('dt', { hasText: row.label }).count() >= 1, true, row.label);
    assert.equal(await root(page).getAttribute('aria-hidden'), 'true');
    assert.equal(await root(page).getAttribute('data-kind'), 'wifi');
    await shot(page, 'wifi');
  });
});

test('the shared Rust wire fixture renders verbatim as the open event payload', async () => {
  const payload = JSON.parse(readFileSync(new URL('../../fixtures/network-card-open-payload.json', import.meta.url), 'utf8'));
  await withFixture(NAME, 'wire-fixture', { contextOptions: { viewport: SIZE } }, async ({ page, base }) => {
    await open(page, base);
    await page.evaluate((value) => window.fixture.open(value), payload);
    await page.getByTestId('network-card-title').getByText('Home-5G').waitFor();
    assert.equal(await page.locator('[data-testid="network-card"] dt').count(), payload.card.rows.length);
    assert.equal(await page.getByTestId('network-card-chip').innerText(), 'WPA3');
    const facts = await page.evaluate(FACTS);
    assert.ok(facts.bottom <= facts.vh && facts.spill === 0, JSON.stringify(facts));
  });
});

test('offline and Ethernet cards fit and use the right header', async () => {
  await withFixture(NAME, 'kinds', { contextOptions: { viewport: SIZE } }, async ({ page, base }) => {
    await open(page, base);
    await show(page, OFFLINE);
    await page.getByTestId('network-card-title').getByText('Offline', { exact: true }).waitFor();
    let facts = await page.evaluate(FACTS);
    assert.ok(facts.bottom <= facts.vh && facts.right <= facts.vw && facts.spill === 0, JSON.stringify(facts));
    assert.equal(await page.getByTestId('network-card-chip').count(), 0);
    await shot(page, 'offline');
    await show(page, ETHERNET);
    await page.getByTestId('network-card-title').getByText('Ethernet 2').waitFor();
    facts = await page.evaluate(FACTS);
    assert.ok(facts.bottom <= facts.vh && facts.spill === 0, JSON.stringify(facts));
    assert.equal(await page.getByTestId('network-card-chip').innerText(), 'Online');
    await shot(page, 'ethernet');
  });
});

test('the longest model Rust accepts neither overflows horizontally nor leaves the window', async () => {
  await withFixture(NAME, 'longest', { contextOptions: { viewport: SIZE } }, async ({ page, base }) => {
    await open(page, base);
    await show(page, LONGEST);
    await panel(page).waitFor({ state: 'visible' });
    await page.locator('dt').first().waitFor();
    const facts = await page.evaluate(FACTS);
    assert.ok(facts.scrollW <= facts.clientW + 1, `panel scrollWidth ${facts.scrollW} > ${facts.clientW}`);
    assert.ok(facts.docScrollW <= facts.vw, `document scrollWidth ${facts.docScrollW}`);
    assert.ok(facts.right <= facts.vw && facts.left >= 0, JSON.stringify(facts));
    assert.ok(facts.bottom <= facts.vh, `panel bottom ${facts.bottom} > window ${facts.vh}`);
    assert.equal(facts.spill, 0, 'no text spills out of the panel');
    await shot(page, 'longest');
  });
});

test('a full 39-char IPv6 value is shown whole: wrapped at most 2 lines, never truncated by an ellipsis or clipped', async () => {
  const IPV6 = '2001:0db8:85a3:0000:0000:8a2e:0370:7334';
  assert.equal(IPV6.length, 39);
  await withFixture(NAME, 'ipv6', { contextOptions: { viewport: SIZE } }, async ({ page, base }) => {
    await open(page, base);
    await show(page, { ...WIFI, rows: WIFI.rows.map((row) => (row.label === 'IPv6' ? { ...row, value: IPV6 } : row)) });
    await panel(page).waitFor({ state: 'visible' });
    const value = page.locator('dt', { hasText: 'IPv6' }).locator('xpath=following-sibling::dd[1]');
    await value.waitFor();
    assert.equal((await value.textContent()).trim(), IPV6);
    const facts = await value.evaluate((node, text) => {
      const style = getComputedStyle(node);
      const lineHeight = parseFloat(style.lineHeight) || parseFloat(style.fontSize) * 1.3;
      const range = document.createRange();
      range.selectNodeContents(node);
      const rects = [...range.getClientRects()];
      const box = node.getBoundingClientRect();
      return {
        scrollW: node.scrollWidth, clientW: node.clientWidth, scrollH: node.scrollHeight, clientH: node.clientHeight,
        lines: Math.round(box.height / lineHeight), lineHeight, overflow: style.overflow, textOverflow: style.textOverflow,
        textLeft: Math.min(...rects.map((r) => r.left)), textRight: Math.max(...rects.map((r) => r.right)), boxLeft: box.left, boxRight: box.right,
        textBottom: Math.max(...rects.map((r) => r.bottom)), boxBottom: box.bottom, length: text.length
      };
    }, IPV6);
    assert.ok(facts.scrollW <= facts.clientW + 1, `value is horizontally clipped ${JSON.stringify(facts)}`);
    assert.ok(facts.scrollH <= facts.clientH + 1, `value is vertically clipped (line-clamp ate text) ${JSON.stringify(facts)}`);
    assert.ok(facts.lines <= 2, `at most 2 lines, got ${facts.lines}`);
    assert.ok(facts.textLeft >= facts.boxLeft - 0.5 && facts.textRight <= facts.boxRight + 0.5 && facts.textBottom <= facts.boxBottom + 0.5, 'all text inside the value box');
    assert.notEqual(facts.textOverflow, 'ellipsis', 'values wrap; they are not single-line ellipsised');
    await shot(page, 'ipv6');
  });
});

test('closing clears the card at once and an update swaps the content in place', async () => {
  await withFixture(NAME, 'closing', { contextOptions: { viewport: SIZE } }, async ({ page, base }) => {
    await open(page, base);
    await show(page, WIFI);
    await panel(page).waitFor({ state: 'visible' });
    await show(page, { ...WIFI, subtitle: 'Connected · 28 m' });
    await page.getByTestId('network-card-sub').getByText('Connected · 28 m').waitFor();
    assert.equal(await panel(page).count(), 1, 'same panel, no duplicate');
    await page.evaluate(() => window.fixture.closed());
    await until(page, "!document.querySelector('[data-testid=\"network-card-panel\"]')");
    await show(page, OFFLINE);
    await page.getByTestId('network-card-title').getByText('Offline', { exact: true }).waitFor();
  });
});

test('the content is not focusable: aria-hidden, Tab and clicks do nothing, and no IPC besides the handshake, fit and the hover relay', async () => {
  await withFixture(NAME, 'inert', { contextOptions: { viewport: SIZE } }, async ({ page, base }) => {
    await open(page, base);
    await show(page, WIFI);
    await panel(page).waitFor({ state: 'visible' });
    assert.equal(await page.locator('button, a, input, select, textarea, [tabindex]').count(), 0);
    await page.keyboard.press('Tab');
    assert.equal(await page.evaluate(() => document.activeElement === document.body || document.activeElement === document.documentElement), true);
    await panel(page).click({ force: true });
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 100)));
    const commands = await page.evaluate(() => window.fixture.ledger.map((entry) => entry.command));
    assert.deepEqual(commands.filter((command) => !['surface_ready', 'fit_network_card', 'relay_shell_event'].includes(command)), []);
    const relayed = await page.evaluate(() => window.fixture.ledger.filter((entry) => entry.command === 'relay_shell_event').map((entry) => entry.args.event.payload.state));
    assert.ok(relayed.every((state) => state === 'enter' || state === 'leave'), 'a click is not a pin mode: only enter/leave exist');
  });
});

test('the panel receives the pointer: nothing is click-through and enter/leave are relayed to the top bar', async () => {
  await withFixture(NAME, 'pointer', { contextOptions: { viewport: SIZE } }, async ({ page, base }) => {
    await open(page, base);
    await show(page, WIFI);
    await panel(page).waitFor({ state: 'visible' });
    const box = await panel(page).boundingBox();
    const cx = box.x + box.width / 2;
    const cy = box.y + box.height / 2;
    const hit = await page.evaluate(([x, y]) => document.elementFromPoint(x, y)?.closest('[data-testid="network-card-panel"]') !== null, [cx, cy]);
    assert.equal(hit, true, 'a pointer inside the card hits the card, not a pass-through');
    assert.equal(await page.evaluate(() => getComputedStyle(document.querySelector('[data-testid="network-card-panel"]')).pointerEvents), 'auto');
    const states = () => page.evaluate(() => window.fixture.ledger.filter((entry) => entry.command === 'relay_shell_event').map((entry) => ({ event: entry.args.event.event, state: entry.args.event.payload.state })));
    await page.mouse.move(2, 358);
    await page.mouse.move(cx, cy, { steps: 6 });
    await until(page, "window.fixture.ledger.some((entry) => entry.command === 'relay_shell_event' && entry.args.event.payload.state === 'enter')");
    assert.deepEqual((await states()).at(-1), { event: 'network-card:hover', state: 'enter' });
    await page.mouse.move(cx, cy + 12);
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 100)));
    assert.equal((await states()).filter((entry) => entry.state === 'leave').length, 0, 'moving inside the card never reports a leave');
    await page.mouse.move(box.x + box.width + 6, cy, { steps: 4 });
    await until(page, "window.fixture.ledger.some((entry) => entry.command === 'relay_shell_event' && entry.args.event.payload.state === 'leave')");
    assert.deepEqual((await states()).at(-1), { event: 'network-card:hover', state: 'leave' });
  });
});

test('the card does not start text selection or show a text cursor: user-select none, default cursor, and a drag selects nothing', async () => {
  await withFixture(NAME, 'no-select', { contextOptions: { viewport: SIZE } }, async ({ page, base }) => {
    await open(page, base);
    await show(page, WIFI);
    await panel(page).waitFor({ state: 'visible' });
    const style = await panel(page).evaluate((node) => { const s = getComputedStyle(node); return { select: s.userSelect, webkit: s.webkitUserSelect, cursor: s.cursor }; });
    assert.ok(style.select === 'none' || style.webkit === 'none', `panel user-select: ${JSON.stringify(style)}`);
    assert.notEqual(style.cursor, 'text');
    const box = await panel(page).boundingBox();
    await page.mouse.move(box.x + 12, box.y + 14);
    await page.mouse.down();
    await page.mouse.move(box.x + box.width - 12, box.y + box.height - 12, { steps: 8 });
    await page.mouse.up();
    assert.equal(await page.evaluate(() => String(window.getSelection())), '', 'dragging across the card selects nothing');
    assert.equal(await page.evaluate(() => document.activeElement === document.body || document.activeElement === document.documentElement), true, 'no focus taken');
  });
});

test('the window is fitted to the visible card: the panel sits at the top-left and fit_network_card follows the content height', async () => {
  await withFixture(NAME, 'fit', { contextOptions: { viewport: SIZE } }, async ({ page, base }) => {
    await open(page, base);
    const fits = () => page.evaluate(() => window.fixture.ledger.filter((entry) => entry.command === 'fit_network_card').map((entry) => entry.args.request.heightLogical));
    await show(page, WIFI);
    await panel(page).waitFor({ state: 'visible' });
    await until(page, "window.fixture.ledger.some((entry) => entry.command === 'fit_network_card')");
    let box = await panel(page).boundingBox();
    assert.ok(box.x <= 8 && box.y <= 8, `the panel hugs the window's top-left (shadow inset only): ${JSON.stringify(box)}`);
    const wifiFit = (await fits()).at(-1);
    assert.ok(Number.isInteger(wifiFit), 'a whole number of logical px');
    assert.ok(wifiFit >= Math.ceil(box.y + box.height) - 1 && wifiFit <= Math.ceil(box.y + box.height) + 16, `fit ${wifiFit} covers the panel (${box.y + box.height}) plus at most a shadow margin`);
    await show(page, OFFLINE);
    await page.getByTestId('network-card-title').getByText('Offline', { exact: true }).waitFor();
    await until(page, `window.fixture.ledger.filter((entry) => entry.command === 'fit_network_card').at(-1).args.request.heightLogical < ${wifiFit}`);
    box = await panel(page).boundingBox();
    const offlineFit = (await fits()).at(-1);
    assert.ok(offlineFit >= Math.ceil(box.y + box.height) - 1 && offlineFit <= Math.ceil(box.y + box.height) + 16, `fit ${offlineFit} covers the offline panel`);
    const before = (await fits()).length;
    await page.evaluate(() => window.fixture.closed());
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 150)));
    assert.equal((await fits()).length, before, 'nothing is fitted after the card closed');
  });
});

for (const theme of ['base-dark', 'base-light']) {
  test(`${theme}: title, subtitle and values are readable on the opaque panel and the warn/ok chips are distinguishable`, async () => {
    await withFixture(NAME, `contrast-${theme}`, { contextOptions: { viewport: SIZE } }, async ({ page, base }) => {
      await open(page, base, `?theme=${theme}`);
      await show(page, { ...WIFI, chip: { tone: 'warn', text: 'Metered', shield: false } });
      await panel(page).waitFor({ state: 'visible' });
      const result = await page.evaluate(() => {
        // Computed colours are rgb()/rgba() (0-255) or, for relative-colour tokens, color(srgb r g b [/ a]) (0-1 channels).
        const parse = (value) => {
          const p = value.match(/-?[\d.]+(?:e-?\d+)?/gi).map(Number);
          if (value.trim().startsWith('color(')) return { r: p[0] * 255, g: p[1] * 255, b: p[2] * 255, a: p.length > 3 ? p[3] : 1 };
          return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 };
        };
        const lin = (c) => { const s = c / 255; return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4; };
        const lum = ({ r, g, b }) => 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
        const ratio = (a, b) => { const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x); return (hi + 0.05) / (lo + 0.05); };
        const bg = parse(getComputedStyle(document.querySelector('[data-testid="network-card-panel"]')).backgroundColor);
        const colour = (selector) => parse(getComputedStyle(document.querySelector(selector)).color);
        return {
          title: ratio(colour('[data-testid="network-card-title"]'), bg),
          sub: ratio(colour('[data-testid="network-card-sub"]'), bg),
          label: ratio(colour('dt'), bg),
          value: ratio(colour('dd'), bg),
          chip: ratio(colour('[data-testid="network-card-chip"]'), bg)
        };
      });
      assert.ok(result.title >= 4.5, `title ${result.title}`);
      assert.ok(result.value >= 4.5, `value ${result.value}`);
      assert.ok(result.sub >= 4.5, `subtitle ${result.sub}`);
      assert.ok(result.label >= 3, `label ${result.label}`);
      assert.ok(result.chip >= 3, `chip ${result.chip}`);
    });
  });
}

test('Windows high-contrast (forced colors) keeps the panel bordered and the text visible', async () => {
  await withFixture(NAME, 'forced-colors', { contextOptions: { viewport: SIZE, forcedColors: 'active' } }, async ({ page, base }) => {
    await open(page, base);
    await show(page, WIFI);
    await panel(page).waitFor({ state: 'visible' });
    const border = await panel(page).evaluate((node) => { const s = getComputedStyle(node); return { width: parseFloat(s.borderTopWidth), style: s.borderTopStyle }; });
    assert.ok(border.width >= 1 && border.style !== 'none', `forced-colors needs a real border: ${JSON.stringify(border)}`);
    assert.ok((await page.locator('dd').first().innerText()).length > 0);
  });
});
