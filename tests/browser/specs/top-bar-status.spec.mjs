import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';

// PRD-34 journeys on the production TopBar in real Chromium (island pill update: CPU and memory chips moved into the island
// pill/panel): status widgets follow the `system-status` feed, honour the per-widget preference (live and across a reload),
// hide null values, open the Process Manager from disk, leave network/battery inert, and cost nothing (no subscription)
// when every widget AND the island pill are off.
useBrowser();

const NAME = 'top-bar-status';
const open = async (page, base, query = '') => {
  await page.goto(`${base}${query}`);
  await page.waitForFunction("document.documentElement.dataset.ready === 'true'");
};
const until = (page, expression) => page.waitForFunction(expression, undefined, { timeout: 5000 });
const status = (over = {}) => ({
  battery: { percent: 80, charging: false, onAc: false, saver: false, minutesRemaining: null },
  network: { state: 'connected', kind: 'wifi' },
  cpuPercent: 12,
  memoryPercent: 63,
  disk: { root: 'C:\\', freePercent: 41, freeBytes: 128849018880 },
  ...over
});
const publish = (page, payload) => page.evaluate((value) => window.fixture.publish(value), payload);
const setWidgets = (page, widgets) => page.evaluate((value) => window.fixture.setWidgets(value), widgets);
const setIsland = (page, value) => page.evaluate((on) => window.fixture.setMediaWidget(on), value);
const group = (page) => page.getByRole('group', { name: 'System status' });
const cpu = (page) => page.getByRole('button', { name: /^CPU usage/ });
const memory = (page) => page.getByRole('button', { name: /^Memory usage/ });
const disk = (page) => page.getByRole('button', { name: /^Disk / });
const battery = (page) => page.getByLabel(/^Battery \d+%/);
const network = (page) => page.getByLabel(/^Network /);
const count = (locator) => locator.count();
const shot = async (page, name) => {
  mkdirSync(resultsPath(NAME), { recursive: true });
  await page.screenshot({ path: resultsPath(NAME, `${name}.png`) });
};

test('widgets render from the feed, update on new frames and stay between the controls and the clock', async () => {
  await withFixture(NAME, 'feed-updates', { contextOptions: { viewport: { width: 1280, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await group(page).waitFor();
    assert.match(await battery(page).innerText(), /80%/);
    assert.equal(await count(cpu(page)), 0, 'the CPU chip moved into the island panel');
    assert.equal(await count(memory(page)), 0, 'the memory chip moved into the island panel');
    assert.equal(await network(page).getAttribute('aria-label'), 'Network connected, Wi-Fi');
    assert.equal(await count(disk(page)), 0, 'disk is off by default');

    // Geometry: after the last reorderable control, before the clock, never overlapping the clock.
    const rects = await page.evaluate(() => {
      const box = (element) => { const r = element.getBoundingClientRect(); return { left: r.left, right: r.right, width: r.width, height: r.height }; };
      const controls = Array.from(document.querySelectorAll('[data-top-bar-control]')).map(box);
      const widgets = box(document.querySelector('[role="group"][aria-label="System status"]'));
      const clock = box(document.querySelector('button[aria-label^="Open calendar"]'));
      return { lastControlRight: Math.max(...controls.map((r) => r.right)), widgets, clock };
    });
    assert.ok(rects.widgets.width > 0 && rects.widgets.height > 0);
    assert.ok(rects.widgets.left >= rects.lastControlRight - 0.5, 'widgets start after the controls');
    assert.ok(rects.widgets.right <= rects.clock.left + 0.5, 'widgets end before the clock');
    await shot(page, 'widgets-default');

    await publish(page, status({ battery: { percent: 79, charging: true, onAc: true, saver: false, minutesRemaining: null }, network: { state: 'offline', kind: null }, cpuPercent: 97, memoryPercent: 64 }));
    await until(page, "/^Battery 79%/.test(document.querySelector('[aria-label^=\"Battery\"]')?.getAttribute('aria-label') ?? '')");
    assert.match(await battery(page).getAttribute('aria-label'), /^Battery 79%.*charging/i);
    assert.equal(await network(page).getAttribute('aria-label'), 'Network offline');
    assert.equal(await count(memory(page)), 0);
    await shot(page, 'widgets-updated');
  });
});

test('null values hide their widget: a desktop has no battery, an unreadable disk is blank', async () => {
  await withFixture(NAME, 'null-values', {}, async ({ page, base }) => {
    await open(page, base);
    await setWidgets(page, { battery: true, network: true, cpu: true, memory: true, disk: true });
    await disk(page).waitFor();
    await publish(page, status({ battery: null, disk: null }));
    await until(page, "!document.querySelector('[aria-label^=\"Battery\"]') && !document.querySelector('button[aria-label^=\"Disk \"]')");
    assert.equal(await count(network(page)), 1);
    await publish(page, status());
    await until(page, "!!document.querySelector('button[aria-label^=\"Disk \"]') && !!document.querySelector('[aria-label^=\"Battery\"]')");
  });
});

test('Settings switches (preferences lane) show and hide widgets live and survive a reload', async () => {
  await withFixture(NAME, 'preferences', {}, async ({ page, base }) => {
    await open(page, base);
    await group(page).waitFor();
    await setWidgets(page, { battery: true, network: false, cpu: true, memory: true, disk: true });
    await until(page, "!document.querySelector('[aria-label^=\"Network\"]') && !!document.querySelector('button[aria-label^=\"Disk \"]')");
    assert.match(await disk(page).innerText(), /C: 41% free/);
    assert.equal(await count(cpu(page)), 0, 'cpu flag on still renders no chip');
    assert.equal(await count(memory(page)), 0, 'memory flag on still renders no chip');

    await open(page, base); // reload: the Rust-owned preference document is restored
    await group(page).waitFor();
    assert.equal(await count(disk(page)), 1);
    assert.equal(await count(network(page)), 0);
    assert.equal(await count(cpu(page)), 0);
    assert.equal(await count(memory(page)), 0);
  });
});

test('with every widget off the group disappears; only the island pill keeps the system-status subscription', async () => {
  await withFixture(NAME, 'all-off', {}, async ({ page, base }) => {
    await open(page, base);
    await group(page).waitFor();
    assert.equal(await page.evaluate(() => window.fixture.subscribers()), 1);
    await setWidgets(page, { battery: false, network: false, cpu: false, memory: false, disk: false });
    await until(page, "!document.querySelector('[role=\"group\"][aria-label=\"System status\"]')");
    assert.equal(await page.evaluate(() => window.fixture.subscribers()), 1, 'the island pill still follows CPU/RAM');
    await setIsland(page, false);
    await until(page, 'window.fixture.subscribers() === 0');
    await setWidgets(page, { battery: false, network: false, cpu: true, memory: true, disk: false });
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 150)));
    assert.equal(await page.evaluate(() => window.fixture.subscribers()), 0, 'cpu/memory flags alone never subscribe');
    await setWidgets(page, { battery: false, network: false, cpu: false, memory: false, disk: true });
    await until(page, 'window.fixture.subscribers() === 1');
    assert.equal(await count(disk(page)), 1);
  });
});

test('disk opens the Process Manager; network and battery are inert', async () => {
  await withFixture(NAME, 'clicks', {}, async ({ page, base }) => {
    await open(page, base);
    await setWidgets(page, { battery: true, network: true, cpu: true, memory: true, disk: true });
    await disk(page).waitFor();
    const opens = () => page.evaluate(() => window.fixture.calls('show_process_manager').map((call) => call.args.request));

    for (const [index, widget] of [disk(page)].entries()) {
      await widget.click();
      await until(page, `window.fixture.calls('show_process_manager').length === ${index + 1}`);
    }
    for (const request of await opens()) {
      assert.equal(request.toggle, true);
      assert.ok(Number.isFinite(request.anchorLeft) && request.anchorLeft >= 0);
      assert.ok(Number.isFinite(request.anchorWidth) && request.anchorWidth > 0);
      assert.ok(request.focusPid == null);
    }
    // Keyboard: focus + Enter on the widget button opens too.
    await disk(page).focus();
    await page.keyboard.press('Enter');
    await until(page, "window.fixture.calls('show_process_manager').length === 2");

    // Inert widgets: no button role, no open/show/launch command on click.
    assert.equal(await page.getByRole('button', { name: /^Network/ }).count(), 0);
    assert.equal(await page.getByRole('button', { name: /^Battery/ }).count(), 0);
    const before = await page.evaluate(() => window.fixture.ledger.length);
    await network(page).click({ force: true });
    await battery(page).click({ force: true });
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 150)));
    const added = await page.evaluate((from) => window.fixture.ledger.slice(from).map((entry) => entry.command), before);
    assert.deepEqual(added.filter((command) => /^(open_|show_|launch_)/.test(command)), []);
  });
});

test('a feed error hides the widgets and a later good frame brings them back without a reload', async () => {
  await withFixture(NAME, 'recovery', {}, async ({ page, base }) => {
    await open(page, base);
    await setWidgets(page, { battery: true, network: true, cpu: true, memory: true, disk: true });
    await disk(page).waitFor();
    await page.evaluate(() => window.fixture.fail('failed'));
    await until(page, "!document.querySelector('button[aria-label^=\"Disk \"]')");
    await page.evaluate(() => window.fixture.fail(null));
    await publish(page, status({ disk: { root: 'C:\\', freePercent: 44, freeBytes: 1024 } }));
    await until(page, '/44% free/.test(document.body.innerText)');
  });
});

// Network hover card ("Spec sheet", mockup m2) on the production TopBar in real Chromium. The card itself is the native
// click-through `network-card` window (its renderer is covered by network-card.spec.mjs); here the top bar is proven to drive it:
// the fixture records `show_network_card` / `hide_network_card` in the IPC ledger and answers `get_network_details`
// (`fixture.setNetworkDetails`). Contract: show after 180 ms rest or on focus with `{ request: { anchorLeft, anchorWidth, card } }`
// (anchor = the readout's rect relative to the bar), hide 150 ms after leaving, on blur and on Escape, click inert, no in-bar card.
const showCalls = (page) => page.evaluate(() => window.fixture.calls('show_network_card').map((call) => call.args.request));
const hideCount = (page) => page.evaluate(() => window.fixture.calls('hide_network_card').length);
const setDetails = (page, value) => page.evaluate((details) => window.fixture.setNetworkDetails(details), value);
const detailReads = (page) => page.evaluate(() => window.fixture.calls('get_network_details').length);
const OFFLINE_DETAILS = { connectivity: 'none', metered: null, primary: null, wifi: 'disconnected', ethernet: 'absent' };
const hoverNetwork = async (page) => {
  const box = await network(page).boundingBox();
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  return box;
};
const lastShow = async (page) => (await showCalls(page)).at(-1);
const rowsOf = (request) => Object.fromEntries(request.card.rows.map((row) => [row.label, row.value]));
const WIFI_ROWS = {
  'Band / ch': '5 GHz · 44', Standard: 'Wi-Fi 6', 'Link speed': '866 Mbps', IPv4: '192.168.1.23/24', IPv6: '2001:db8::42',
  Gateway: '192.168.1.1', DNS: '1.1.1.1, 8.8.8.8', Adapter: 'Intel(R) Wi-Fi 6 AX201 160MHz'
};

test('hovering the network readout asks Rust to show the card after a short rest, anchored on the readout, with the mocked details', async () => {
  await withFixture(NAME, 'card-hover', { contextOptions: { viewport: { width: 1280, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    await until(page, "window.fixture.calls('get_network_details').length >= 1");
    const box = await hoverNetwork(page);
    assert.equal((await showCalls(page)).length, 0, 'not the instant the pointer arrives (open delay)');
    await until(page, "window.fixture.calls('show_network_card').length >= 1");
    await until(page, "window.fixture.calls('show_network_card').at(-1).args.request.card.rows.length > 0");
    const request = await lastShow(page);
    assert.ok(Math.abs(request.anchorLeft - box.x) < 1.5, `anchorLeft ${request.anchorLeft} vs ${box.x}`);
    assert.ok(Math.abs(request.anchorWidth - box.width) < 1.5, `anchorWidth ${request.anchorWidth} vs ${box.width}`);
    assert.equal(request.card.kind, 'wifi');
    assert.equal(request.card.title, 'Home-5G');
    assert.equal(request.card.subtitle, 'Connected');
    assert.equal(request.card.signalBars, 4);
    assert.deepEqual(request.card.chip, { tone: 'neutral', text: 'WPA3', shield: true });
    assert.deepEqual(rowsOf(request), WIFI_ROWS);
    assert.equal(await hideCount(page), 0);
    // The label contract is untouched; the readout is described by in-bar text (the card is another window).
    assert.equal(await network(page).getAttribute('aria-label'), 'Network connected, Wi-Fi');
    assert.equal(await network(page).getAttribute('role'), 'img');
    const describedBy = await network(page).getAttribute('aria-describedby');
    assert.ok(describedBy, 'described by the in-bar card text when rows exist');
    assert.match(await page.locator(`[id="${describedBy}"]`).textContent(), /Home-5G.*Band \/ ch: 5 GHz · 44/s);
    assert.equal(await page.getByTestId('network-card').count(), 0, 'no in-bar card');
    await shot(page, 'network-readout-hover');
  });
});

test('the show request is as fast as the task previews: sent within 330 ms of the pointer resting (180 ms delay)', async () => {
  await withFixture(NAME, 'card-fast', { contextOptions: { viewport: { width: 1280, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    await until(page, "window.fixture.calls('get_network_details').length >= 1");
    await hoverNetwork(page);
    await page.waitForFunction("window.fixture.calls('show_network_card').length >= 1", undefined, { timeout: 330, polling: 10 });
  });
});

test('the card is never rendered inside the 32px bar (the bar is far too short to hold it)', async () => {
  await withFixture(NAME, 'card-not-in-bar', { contextOptions: { viewport: { width: 1280, height: 120 } } }, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    await hoverNetwork(page);
    await until(page, "window.fixture.calls('show_network_card').length >= 1");
    assert.equal(await page.evaluate(() => document.querySelectorAll('[role="tooltip"][data-open]:not(.top-bar-widget-tooltip)').length), 0);
    assert.equal(await page.evaluate(() => document.querySelectorAll('dl, dt, dd').length), 0, 'no spec-sheet rows in the bar document');
  });
});

test('leaving the readout hides the card after the delay; re-entering inside the delay keeps it', async () => {
  await withFixture(NAME, 'card-leave', { contextOptions: { viewport: { width: 1280, height: 400 } } }, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    const box = await hoverNetwork(page);
    await until(page, "window.fixture.calls('show_network_card').length >= 1");
    await page.mouse.move(box.x + box.width / 2, 300);
    assert.equal(await hideCount(page), 0, 'hide delay: not instantly');
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 400)));
    assert.equal(await hideCount(page), 0, 're-entering cancelled the hide');
    await page.mouse.move(box.x + box.width / 2, 300);
    await until(page, "window.fixture.calls('hide_network_card').length === 1");
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 400)));
    assert.equal(await hideCount(page), 1, 'exactly one hide');
  });
});

test('the pointer can move into the card: a card enter report keeps it open, a card leave report hides it after the delay', async () => {
  await withFixture(NAME, 'card-into', { contextOptions: { viewport: { width: 1280, height: 400 } } }, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    const box = await hoverNetwork(page);
    await until(page, "window.fixture.calls('show_network_card').length >= 1");
    await page.mouse.move(box.x + box.width / 2, 300);
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 50)));
    await page.evaluate(() => window.fixture.cardHover('enter'));
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 500)));
    assert.equal(await hideCount(page), 0, 'pointer in the card: stays open past the hide delay');
    await page.evaluate(() => window.fixture.cardHover('leave'));
    assert.equal(await hideCount(page), 0, 'not instantly');
    await until(page, "window.fixture.calls('hide_network_card').length === 1");
  });
});

test('a pointer that passes over the readout without resting never shows the card', async () => {
  await withFixture(NAME, 'card-flyby', { contextOptions: { viewport: { width: 1280, height: 400 } } }, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    const box = await hoverNetwork(page);
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 60)));
    await page.mouse.move(box.x + box.width / 2, 300);
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 500)));
    assert.equal((await showCalls(page)).length, 0);
    assert.equal(await hideCount(page), 0);
  });
});

test('clicking the readout neither hides the card nor calls any other command', async () => {
  await withFixture(NAME, 'card-click', {}, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    await hoverNetwork(page);
    await until(page, "window.fixture.calls('show_network_card').length >= 1");
    const before = await page.evaluate(() => window.fixture.ledger.length);
    await network(page).click();
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 200)));
    assert.equal(await hideCount(page), 0);
    const added = await page.evaluate((from) => window.fixture.ledger.slice(from).map((entry) => entry.command), before);
    assert.deepEqual(added.filter((command) => !['get_network_details', 'show_network_card'].includes(command)), []);
  });
});

test('keyboard: Tab reaches the readout and shows the card, Escape hides it and focus stays', async () => {
  await withFixture(NAME, 'card-keyboard', {}, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    const onReadout = () => page.evaluate(() => /^Network /.test(document.activeElement?.getAttribute('aria-label') ?? ''));
    let reached = false;
    for (let step = 0; step < 60 && !reached; step += 1) {
      await page.keyboard.press('Tab');
      reached = await onReadout();
    }
    assert.ok(reached, 'the network readout is in the tab order');
    await until(page, "window.fixture.calls('show_network_card').length >= 1");
    await page.keyboard.press('Escape');
    await until(page, "window.fixture.calls('hide_network_card').length >= 1");
    assert.equal(await onReadout(), true, 'focus stays on the readout');
    await page.keyboard.press('Tab');
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 300)));
    assert.ok((await hideCount(page)) >= 1);
    const showsBefore = (await showCalls(page)).length;
    await page.keyboard.press('Shift+Tab');
    await until(page, `window.fixture.calls('show_network_card').length > ${showsBefore}`);
    await page.keyboard.press('Tab');
    await until(page, 'window.fixture.calls(\'hide_network_card\').length >= 2');
  });
});

test('reads details on mount and per {state, kind} change only, refreshes while open and stops when closed', async () => {
  await withFixture(NAME, 'card-reads', { contextOptions: { viewport: { width: 1280, height: 400 } } }, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    await until(page, "window.fixture.calls('get_network_details').length === 1");
    await publish(page, status({ cpuPercent: 80, memoryPercent: 90 }));
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 300)));
    assert.equal(await detailReads(page), 1, 'a CPU/RAM-only frame never reads details');
    const box = await hoverNetwork(page);
    await until(page, "window.fixture.calls('show_network_card').length >= 1");
    const opened = await detailReads(page);
    await until(page, `window.fixture.calls('get_network_details').length > ${opened}`);
    await page.mouse.move(box.x + box.width / 2, 300);
    await until(page, "window.fixture.calls('hide_network_card').length === 1");
    const closed = await detailReads(page);
    const shown = (await showCalls(page)).length;
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 2400)));
    assert.equal(await detailReads(page), closed, 'no polling while the card is closed');
    assert.equal((await showCalls(page)).length, shown, 'no show re-sends while closed');
  });
});

test('offline: the shown card names the last network seen this session, how long ago, and both transports', async () => {
  await withFixture(NAME, 'card-offline', { contextOptions: { viewport: { width: 1280, height: 400 } } }, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    await until(page, "window.fixture.calls('get_network_details').length >= 1");
    await setDetails(page, OFFLINE_DETAILS);
    await publish(page, status({ network: { state: 'offline', kind: null } }));
    await until(page, "document.querySelector('[aria-label=\"Network offline\"]')");
    await hoverNetwork(page);
    await until(page, "window.fixture.calls('show_network_card').at(-1)?.args.request.card.rows.length > 0");
    const request = await lastShow(page);
    assert.equal(request.card.kind, 'offline');
    assert.equal(request.card.title, 'Offline');
    assert.equal(request.card.subtitle, 'No connection');
    assert.equal(request.card.chip, null);
    const rows = rowsOf(request);
    assert.equal(rows['Last network'], 'Home-5G');
    assert.match(rows.Disconnected, /^(< 1 m|\d+ m) ago$/);
    assert.equal(rows['Wi-Fi'], 'Not connected');
    assert.equal(rows.Ethernet, 'No adapter');
  });
});

test('a failed details read still shows a header-only card: no rows, no chip, no error text, no description link', async () => {
  await withFixture(NAME, 'card-failed', { failOnPageError: false }, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    await setDetails(page, undefined);
    await publish(page, status({ network: { state: 'connected', kind: 'ethernet' } }));
    await until(page, "window.fixture.calls('get_network_details').length >= 2");
    await hoverNetwork(page);
    await until(page, "window.fixture.calls('show_network_card').length >= 1");
    const request = await lastShow(page);
    assert.deepEqual(request.card, { kind: 'ethernet', signalBars: null, title: 'Ethernet', subtitle: 'Connected', chip: null, rows: [] });
    assert.equal(await network(page).getAttribute('aria-describedby'), null);
    assert.equal(await network(page).getAttribute('aria-label'), 'Network connected, Ethernet');
  });
});

test('network-card:closed from Rust resets the bar: no hide is sent and the next hover shows the card again', async () => {
  await withFixture(NAME, 'card-closed-event', { contextOptions: { viewport: { width: 1280, height: 400 } } }, async ({ page, base }) => {
    await open(page, base);
    await network(page).waitFor();
    const box = await hoverNetwork(page);
    await until(page, "window.fixture.calls('show_network_card').length >= 1");
    await page.evaluate(() => window.fixture.closeCard());
    await page.mouse.move(box.x + box.width / 2, 300);
    await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 500)));
    assert.equal(await hideCount(page), 0, 'Rust already closed it');
    const shown = (await showCalls(page)).length;
    await hoverNetwork(page);
    await until(page, `window.fixture.calls('show_network_card').length > ${shown}`);
  });
});
