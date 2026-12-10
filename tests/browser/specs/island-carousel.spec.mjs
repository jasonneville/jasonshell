import assert from 'node:assert/strict';
import { mkdirSync } from 'node:fs';
import test from 'node:test';
import { resultsPath } from '../support/browser.mjs';
import { useBrowser, withFixture } from '../support/harness.mjs';
import { decodePng, luminance } from '../support/png.mjs';

// Island panel carousel + weather journeys in real Chromium: the PRODUCTION IslandPanelSurface (window `island-panel`) behind
// the real @tauri-apps/api transport, in the fixed 380x600 flyout. The forecast, the geocoder and the `weather` UI-state section
// are mocked in tests/browser/island-panel/main.ts (flags documented there); Rust's real behaviour is pinned by the cargo
// tests (src/weather_tests.rs, tests/weather_wiring.rs). Component-level coverage: tests/components/island-*.test.ts.
//   * Media | Weather tabs: click, neighbour buttons, dots, ArrowLeft/Right/Home/End, 1/2, Ctrl+PageDown/PageUp, wheel;
//     keys are ignored in editable fields (a contenteditable region needs a real engine, so it is checked here).
//   * Weather renders from the mocked forecast and the whole tab fits 380x600 with no scrolling in either direction.
//   * A city is added through typed search (debounced, no location control), saved through `save_weather_state`, and the
//     opening tab / units survive a reload. Escape closes the city manager before the panel; Tab is trapped in the sheet.
//   * Reduced motion swaps instantly; forced colors drops the sky background; the window box never changes between tabs.
useBrowser();

const PANEL = 'island-panel';
const VIEWPORT = { contextOptions: { viewport: { width: 380, height: 600 } } };
const CITIES = '?cities=seattle,tokyo,london';
const open = async (page, base, query = '') => {
  await page.goto(`${base}${query}`);
  await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
};
const settle = (page, ms = 120) => page.evaluate((delay) => new Promise((resolve) => setTimeout(resolve, delay)), ms);
const calls = (page, command) => page.evaluate((name) => window.fixture.calls(name).map((call) => call.args), command);
const weatherState = (page) => page.evaluate(() => window.fixture.weatherState());
const shot = async (page, name) => {
  mkdirSync(resultsPath('island-carousel'), { recursive: true });
  await page.screenshot({ path: resultsPath('island-carousel', `${name}.png`) });
};
const dialog = (page) => page.getByRole('dialog', { name: 'Island hub' });
const panelTab = (page, name) => page.getByRole('tablist', { name: 'Panel' }).getByRole('tab', { name });
const expectSelected = async (page, pattern) => {
  await page.waitForFunction(({ source }) => {
    const tab = document.querySelector('[role="tablist"][aria-label="Panel"] [role="tab"][aria-selected="true"]');
    return !!tab && new RegExp(source).test((tab.getAttribute('aria-label') ?? tab.textContent ?? '').trim());
  }, { source: pattern.source }, { timeout: 5000 });
};
const isFocused = (locator) => locator.evaluate((element) => element === document.activeElement);
// V3 city picker: the hero city button ("<label>. Change city") opens the "Saved cities" slide-over; "Manage cities…" leads to the sheet.
const cityButton = (page) => page.getByRole('button', { name: /Change city/ });
const picker = (page) => page.getByRole('dialog', { name: 'Saved cities' });
const pickerRows = (page) => picker(page).getByRole('list').getByRole('button');
const pickerRow = (page, name) => picker(page).getByRole('list').getByRole('button', { name: new RegExp(`^${name}`) });
const filterBox = (page) => picker(page).getByRole('searchbox', { name: 'Filter saved cities' });
const openPicker = async (page) => { await cityButton(page).click(); await picker(page).waitFor(); };
const openManager = async (page) => {
  await openPicker(page);
  await picker(page).getByRole('button', { name: /^Manage cities/ }).click();
  const manager = page.getByRole('dialog', { name: 'Manage cities' });
  await manager.waitFor();
  return manager;
};
const activeName = (page) => page.evaluate(() => document.activeElement?.getAttribute('aria-label') ?? document.activeElement?.textContent?.trim() ?? '');
const cityShown = (page, pattern) => page.waitForFunction((source) => new RegExp(source).test(document.querySelector('[data-testid="weather-city"]')?.textContent ?? ''), pattern.source);

// ------------------------------------------------------------------------------------------------ switching

test('carousel: the panel is one dialog with a Panel tablist, one tabpanel and header neighbour buttons', async () => {
  await withFixture(PANEL, 'structure', VIEWPORT, async ({ page, base }) => {
    await open(page, base, CITIES);
    await dialog(page).waitFor();
    assert.equal(await page.getByRole('tablist', { name: 'Panel' }).getByRole('tab').count(), 3);
    assert.equal(await page.getByRole('tabpanel').count(), 1);
    assert.equal(await panelTab(page, /^Media/).getAttribute('title'), 'Media (1)');
    assert.equal(await panelTab(page, /^Weather/).getAttribute('title'), 'Weather (2)');
    assert.equal(await panelTab(page, /^News/).getAttribute('title'), 'News (3)');
    assert.equal(await panelTab(page, /^Media/).getAttribute('tabindex'), '0');
    assert.equal(await panelTab(page, /^Weather/).getAttribute('tabindex'), '-1');
    assert.equal(await page.getByRole('button', { name: 'Previous: Media' }).count(), 0, 'no previous on the first tab');
    assert.equal(await page.getByRole('button', { name: 'Next: Weather' }).count(), 1);
    const heading = page.getByRole('heading', { level: 2 });
    assert.equal(await page.getByRole('tabpanel').getAttribute('aria-labelledby'), await heading.getAttribute('id'));
    await shot(page, 'media-tab');
  });
});

test('carousel: click, neighbour buttons, arrows, digits, Ctrl+Page keys and the wheel all switch, clamped', async () => {
  await withFixture(PANEL, 'switching', VIEWPORT, async ({ page, base }) => {
    await open(page, base, CITIES);
    await dialog(page).waitFor();

    await panelTab(page, /^Weather/).click();
    await expectSelected(page, /^Weather/);
    await page.getByRole('button', { name: 'Next: News' }).click();
    await expectSelected(page, /^News/);
    assert.equal(await page.getByTestId('island-carousel-header').getByRole('button', { name: /^Next/ }).count(), 0, 'no next on the last tab');
    await page.getByRole('button', { name: 'Previous: Weather' }).click();
    await expectSelected(page, /^Weather/);
    await page.getByRole('button', { name: 'Previous: Media' }).click();
    await expectSelected(page, /^Media/);
    await page.getByRole('button', { name: 'Next: Weather' }).click();
    await expectSelected(page, /^Weather/);

    await page.keyboard.press('1');
    await expectSelected(page, /^Media/);
    await page.keyboard.press('2');
    await expectSelected(page, /^Weather/);
    await page.keyboard.press('3');
    await expectSelected(page, /^News/);
    await page.keyboard.press('0');
    await page.keyboard.press('4');
    await expectSelected(page, /^News/);
    await page.keyboard.press('Control+PageUp');
    await expectSelected(page, /^Weather/);
    await page.keyboard.press('Control+PageUp');
    await expectSelected(page, /^Media/);
    await page.keyboard.press('Control+PageUp');
    await expectSelected(page, /^Media/);
    await page.keyboard.press('Control+PageDown');
    await expectSelected(page, /^Weather/);
    await page.keyboard.press('Control+PageDown');
    await expectSelected(page, /^News/);
    await page.keyboard.press('Control+PageDown');
    await expectSelected(page, /^News/);

    await panelTab(page, /^News/).focus();
    await page.keyboard.press('ArrowLeft');
    await expectSelected(page, /^Weather/);
    assert.equal(await isFocused(panelTab(page, /^Weather/)), true, 'focus follows the selection');
    await page.keyboard.press('ArrowLeft');
    await expectSelected(page, /^Media/);
    await page.keyboard.press('ArrowLeft');
    await expectSelected(page, /^Media/);
    await page.keyboard.press('End');
    await expectSelected(page, /^News/);
    await page.keyboard.press('Home');
    await expectSelected(page, /^Media/);
    await page.keyboard.press('ArrowRight');
    await expectSelected(page, /^Weather/);

    await page.getByTestId('island-carousel-header').hover();
    await page.mouse.wheel(0, -120);
    await expectSelected(page, /^Media/);
    await settle(page, 320);
    await page.mouse.wheel(0, 120);
    await expectSelected(page, /^Weather/);
    await settle(page, 320);
    await page.mouse.wheel(0, 120);
    await expectSelected(page, /^News/);
    await settle(page, 320);
    await page.mouse.wheel(0, 120);
    await settle(page, 60);
    await expectSelected(page, /^News/);
    // One carousel pane (News adds its own section tabpanel inside it: docs/plans/island-news-tab.md 3.12).
    assert.equal(await page.locator('.island-tabpanel[role="tabpanel"]').count(), 1);
  });
});

test('carousel: shortcut keys are ignored inside input, textarea, select and contenteditable fields', async () => {
  await withFixture(PANEL, 'editable', VIEWPORT, async ({ page, base }) => {
    await open(page, base, CITIES);
    await dialog(page).waitFor();
    await page.evaluate(() => {
      const host = document.querySelector('[role="dialog"]');
      for (const html of ['<input id="e-input">', '<textarea id="e-text"></textarea>', '<select id="e-select"><option>a</option></select>', '<div id="e-edit" contenteditable="true" style="min-height:20px"></div>']) {
        host.insertAdjacentHTML('beforeend', html);
      }
    });
    for (const id of ['e-input', 'e-text', 'e-select', 'e-edit']) {
      await page.locator(`#${id}`).focus();
      await page.keyboard.press('2');
      await page.keyboard.press('Control+PageDown');
      await settle(page, 60);
      await expectSelected(page, /^Media/);
    }
    assert.equal(await page.locator('#e-input').inputValue(), '2', 'the digit was typed into the field');
  });
});

test('carousel: the window box is identical on both tabs and neither tab scrolls', async () => {
  await withFixture(PANEL, 'fixed-size', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await page.waitForFunction(() => document.getAnimations().every((animation) => animation.playState !== 'running'));
    const measure = () => page.evaluate(() => {
      const box = document.querySelector('[role="dialog"]').getBoundingClientRect();
      const root = document.documentElement;
      return { width: Math.round(box.width), height: Math.round(box.height), overflowY: root.scrollHeight > root.clientHeight + 1, overflowX: root.scrollWidth > root.clientWidth + 1 };
    });
    const weather = await measure();
    await panelTab(page, /^Media/).click();
    await expectSelected(page, /^Media/);
    await settle(page, 400);
    const media = await measure();
    assert.deepEqual({ width: media.width, height: media.height }, { width: weather.width, height: weather.height }, 'the panel box never changes between tabs');
    assert.equal(weather.height, 600);
    assert.equal(weather.width, 380);
    for (const [name, m] of [['weather', weather], ['media', media]]) {
      assert.equal(m.overflowY, false, `${name}: no vertical scroll at 380x600`);
      assert.equal(m.overflowX, false, `${name}: no horizontal scroll`);
    }
    await shot(page, 'media-fixed');
  });
});

test('media tab at 600px: the CPU and RAM rings sit at the bottom edge of the panel under the waveform', async () => {
  await withFixture(PANEL, 'rings-bottom', VIEWPORT, async ({ page, base }) => {
    await open(page, base);
    await page.getByTestId('island-ring-cpu').waitFor();
    await page.waitForFunction(() => document.getAnimations().every((animation) => animation.playState !== 'running'));
    const [cpu, ram, wave] = await page.evaluate(() => ['island-ring-cpu', 'island-ring-ram', 'island-waveform'].map((id) => {
      const r = document.querySelector(`[data-testid="${id}"]`).getBoundingClientRect();
      return { id, top: r.top, bottom: r.bottom };
    }));
    assert.ok(cpu.bottom <= 600 && ram.bottom <= 600, 'inside the window');
    assert.ok(cpu.bottom >= 520 && ram.bottom >= 520, `rings are pinned low (cpu ${cpu.bottom}, ram ${ram.bottom})`);
    assert.ok(wave.bottom < cpu.top, 'the waveform is above the rings');
  });
});

// ------------------------------------------------------------------------------------------------ weather content

test('weather: renders hero, precipitation line, 24 h graph, five days and four tiles from the mocked forecast inside 380x600', async () => {
  await withFixture(PANEL, 'weather-render', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    assert.equal((await page.getByTestId('weather-temp').innerText()).trim(), '20°');
    assert.match((await page.getByTestId('weather-condition').innerText()).replace(/\s+/g, ' '), /^Rain · Feels 18° · H 22° L 12°$/);
    assert.match(await page.getByTestId('weather-city').innerText(), /Seattle/);
    assert.match(await page.getByTestId('weather-precip').innerText(), /Rain (stops in|starting in) ~\d+ min|Rain continuing|No rain expected/);
    assert.equal(await page.getByTestId('weather-precip-bar').count(), 4);
    assert.equal(await page.getByRole('img', { name: /Temperature next 12 hours/ }).count(), 0, 'the 12 hour curve is replaced by the graph');
    const graphGroup = page.getByRole('group', { name: /^Temperature, next 24 hours: from 20° now, high 21°, low 10°\./ });
    assert.equal(await graphGroup.count(), 1);
    assert.equal(await graphGroup.getAttribute('aria-roledescription'), 'interactive chart');
    assert.equal(await page.getByRole('tablist', { name: 'Graph metric' }).getByRole('tab').count(), 8, '7 metrics + the Radar tab at 380x600');
    assert.equal(await page.getByTestId('weather-graph-readout').innerText().then((value) => value.replace(/\s+/g, ' ').trim()), 'Now 20° · Feels 18° · Rain');
    assert.equal(await page.getByRole('list', { name: '5-day forecast' }).count(), 1);
    assert.equal(await page.getByRole('list', { name: /^Next \d+ hours$/ }).count(), 0, 'no hour strip in the compact tier');
    assert.equal(await page.getByRole('dialog', { name: 'Island hub' }).getAttribute('data-panel-tier'), 'compact');
    assert.equal(await page.getByTestId('weather-radar').count(), 0, 'the radar card is not shown by default in the compact tier');
    assert.equal(await page.getByTestId('weather-day').count(), 5);
    for (const [id, label] of [['wind', /Wind/], ['uv', /UV/], ['sun', /Sun(set|rise)/], ['humidity', /Humidity/]]) {
      assert.match(await page.getByTestId(`weather-tile-${id}`).innerText(), label, id);
    }
    assert.match(await page.getByTestId('weather-tile-wind').innerText(), /14 km\/h[\s\S]*SW[\s\S]*gusts 24/);
    assert.match(await page.getByTestId('weather-tile-humidity').innerText(), /55%[\s\S]*AQI 41 Good/);
    assert.match(await page.getByTestId('weather-updated').innerText(), /^Updated (just now|\d+ min ago)$/);
    assert.equal(await page.getByRole('tablist', { name: 'Saved cities' }).count(), 0, 'the dot pager is gone');
    assert.equal(await page.getByRole('button', { name: 'Previous city' }).count() + await page.getByRole('button', { name: 'Next city' }).count(), 0);
    assert.equal(await cityButton(page).getAttribute('aria-haspopup'), 'dialog');
    assert.equal(await cityButton(page).getAttribute('aria-expanded'), 'false');

    const fit = await page.evaluate(() => {
      const root = document.documentElement;
      const outside = [];
      const check = (name, element) => {
        const r = element.getBoundingClientRect();
        if (r.bottom > 600.5 || r.right > 380.5 || r.left < -0.5 || r.top < -0.5) outside.push([name, Math.round(r.top), Math.round(r.bottom), Math.round(r.left), Math.round(r.right)]);
      };
      for (const id of ['weather-city', 'weather-temp', 'weather-condition', 'weather-precip', 'weather-tile-wind', 'weather-tile-uv', 'weather-tile-sun', 'weather-tile-humidity', 'weather-updated', 'weather-graph-readout']) check(id, document.querySelector(`[data-testid="${id}"]`));
      check('graph', document.querySelector('[aria-roledescription="interactive chart"]'));
      check('metric tablist', document.querySelector('[role="tablist"][aria-label="Graph metric"]'));
      if (document.querySelector('.chip.state')) outside.push(['state chip must not exist on the island']);
      document.querySelectorAll('[data-testid="weather-day"]').forEach((row) => check('weather-day', row));
      check('city button', [...document.querySelectorAll('button')].find((button) => /Change city/.test(button.getAttribute('aria-label') ?? '')));
      if ([...document.querySelectorAll('button')].some((button) => button.textContent.trim() === 'Cities')) outside.push(['footer Cities button still present']);
      const panel = document.querySelector('[role="tabpanel"]');
      return { outside, vertical: root.scrollHeight > root.clientHeight + 1, panelOverflow: panel.scrollHeight > panel.clientHeight + 1, horizontal: root.scrollWidth > root.clientWidth + 1 };
    });
    assert.deepEqual(fit.outside, [], 'everything lies inside the 380x600 window');
    assert.equal(fit.vertical, false, 'no vertical scroll');
    assert.equal(fit.panelOverflow, false, 'the tab panel itself does not scroll');
    assert.equal(fit.horizontal, false, 'no horizontal scroll');
    await shot(page, 'weather-tab');
  });
});

test('weather: AQI is left out when the air quality service has no value', async () => {
  await withFixture(PANEL, 'weather-no-aqi', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather&aqi=null`);
    await page.getByTestId('weather-temp').waitFor();
    const text = await page.getByTestId('weather-tile-humidity').innerText();
    assert.match(text, /55%/);
    assert.doesNotMatch(text, /AQI/);
  });
});

test('weather: the unit toggle reformats without refetching and is saved through save_weather_state', async () => {
  await withFixture(PANEL, 'weather-units', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    const fetches = (await calls(page, 'weather_forecast')).length;
    const units = page.getByRole('group', { name: 'Units' });
    assert.equal(await units.getByRole('button', { name: '°C' }).getAttribute('aria-pressed'), 'true');
    await units.getByRole('button', { name: '°F' }).click();
    await page.waitForFunction(() => document.querySelector('[data-testid="weather-temp"]').textContent.trim() === '68°');
    assert.equal(await units.getByRole('button', { name: '°F' }).getAttribute('aria-pressed'), 'true');
    assert.match(await page.getByTestId('weather-tile-wind').innerText(), /9 mph/);
    assert.equal((await calls(page, 'weather_forecast')).length, fetches, 'no refetch');
    await page.waitForFunction(() => window.fixture.weatherState()?.units === 'imperial');
    assert.equal((await calls(page, 'save_ui_state')).length, 0, 'the panel never uses the generic writer');
  });
});

test('weather: the bracket keys step the shown city when no dialog is open and the choice is saved', async () => {
  await withFixture(PANEL, 'weather-brackets', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    assert.match(await page.getByTestId('weather-city').innerText(), /Seattle/);
    await page.keyboard.press(']');
    await cityShown(page, /Tokyo/);
    await page.keyboard.press(']');
    await cityShown(page, /London/);
    await page.keyboard.press(']');
    await settle(page, 120);
    assert.match(await page.getByTestId('weather-city').innerText(), /London/, 'clamped at the last city');
    await page.keyboard.press('[');
    await cityShown(page, /Tokyo/);
    await page.waitForFunction(() => window.fixture.weatherState()?.activeCityId === 'om:1850147');
  });
});

// ------------------------------------------------------------------------------------------------ city picker (V3 slide-over)

test('picker: a real click opens a left slide-over under the header with a row per city, all forecasts requested, focus on the current row', async () => {
  await withFixture(PANEL, 'picker-open', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    assert.equal((await calls(page, 'weather_forecast')).length, 1);
    await cityButton(page).click();
    const sheet = picker(page);
    await sheet.waitFor();
    assert.equal(await sheet.getAttribute('aria-modal'), 'true');
    assert.equal(await cityButton(page).getAttribute('aria-expanded'), 'true');
    await sheet.getByRole('heading', { name: 'Saved cities' }).waitFor();
    assert.equal(await filterBox(page).getAttribute('placeholder'), 'Filter cities');
    assert.equal(await pickerRows(page).count(), 3);
    await page.waitForFunction(() => window.fixture.calls('weather_forecast').length === 3);
    const asked = (await calls(page, 'weather_forecast')).map((c) => Math.round(c.latitude)).sort((x, y) => x - y);
    assert.deepEqual(asked, [36, 48, 52], 'one request per saved city (Tokyo, Seattle, London)');
    assert.equal(await isFocused(pickerRow(page, 'Seattle')), true, 'focus starts on the current city row');
    assert.equal(await pickerRow(page, 'Seattle').getAttribute('aria-current'), 'true');
    assert.equal(await picker(page).locator('[aria-current="true"]').count(), 1);
    const rowText = await pickerRows(page).allInnerTexts();
    assert.doesNotMatch(rowText.join('\n'), /NaN|undefined|null/);
    await page.waitForFunction(() => [...document.querySelectorAll('[role="dialog"][aria-label="Saved cities"] ul button')].every((b) => /\d°/.test(b.textContent)));
    assert.match(await pickerRow(page, 'Tokyo').getAttribute('aria-label') ?? await pickerRow(page, 'Tokyo').innerText(), /Tokyo, Tokyo, Japan, 20°, Rain, high 22°, low 12°, local time \d{1,2}:\d{2} (AM|PM)$/);

    await page.waitForFunction(() => { const d = document.querySelector('[role="dialog"][aria-label="Saved cities"]'); return d && d.getAnimations({ subtree: true }).every((a) => a.playState !== 'running'); });
    const box = await sheet.boundingBox();
    const header = await page.getByTestId('island-carousel-header').boundingBox();
    assert.ok(box.x <= 1, `slides in from the left edge (x=${box.x})`);
    assert.ok(Math.abs(box.width - 320) <= 1.5, `width min(320px, 100% - 48px) (${box.width})`);
    assert.ok(box.y >= header.y + header.height - 1, 'sits below the carousel header');
    assert.ok(box.y + box.height <= 600.5, 'does not run below the window');
    const scrim = await page.evaluate(() => { const el = document.elementFromPoint(365, 300); return !!el && !el.closest('[role="dialog"][aria-label="Saved cities"]'); });
    assert.equal(scrim, true, 'the rest of the panel is covered by a scrim');
    await shot(page, 'picker-open');
  });
});

test('picker: Enter and Space on the focused city button open it, Escape closes it and focus returns', async () => {
  await withFixture(PANEL, 'picker-keys-open', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    for (const key of ['Enter', 'Space']) {
      await cityButton(page).focus();
      await page.keyboard.press(key);
      await picker(page).waitFor();
      await page.keyboard.press('Escape');
      await picker(page).waitFor({ state: 'detached' });
      assert.equal(await isFocused(cityButton(page)), true, `focus back after ${key}`);
    }
  });
});

test('picker: typing filters the rows, ArrowDown and Enter pick the match, the city shows and the choice is saved and survives a reload', async () => {
  await withFixture(PANEL, 'picker-filter', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await openPicker(page);
    const search = filterBox(page);
    await search.focus();
    await search.pressSequentially('LOnd', { delay: 30 });
    assert.equal(await pickerRows(page).count(), 1);
    await search.fill('japan');
    assert.equal(await pickerRows(page).count(), 1, 'matches the country in the full label');
    assert.match(await pickerRows(page).first().innerText(), /Tokyo/);
    await search.fill('zzz');
    assert.equal(await pickerRows(page).count(), 0);
    assert.equal((await picker(page).getByRole('status').innerText()).trim(), 'No saved city matches “zzz”');
    await search.fill('tok');
    await page.keyboard.press('ArrowDown');
    assert.equal(await isFocused(pickerRow(page, 'Tokyo')), true, 'ArrowDown moves from the filter to the first visible row');
    await search.focus();
    await page.keyboard.press('Enter');
    await picker(page).waitFor({ state: 'detached' });
    await cityShown(page, /Tokyo/);
    assert.equal(await isFocused(cityButton(page)), true, 'focus returns to the city button');
    await page.waitForFunction(() => window.fixture.weatherState()?.activeCityId === 'om:1850147');
    assert.equal((await calls(page, 'weather_search_cities')).length, 0, 'filtering is client side');
    assert.equal((await calls(page, 'save_ui_state')).length, 0);
    await page.reload();
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await page.getByTestId('weather-temp').waitFor();
    assert.match(await page.getByTestId('weather-city').innerText(), /Tokyo/, 'the picked city is remembered');
    await openPicker(page);
    assert.equal(await filterBox(page).inputValue(), '', 'the filter is empty on every open');
  });
});

test('picker: the filter is reset when the picker reopens', async () => {
  await withFixture(PANEL, 'picker-reset', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await openPicker(page);
    await filterBox(page).fill('lon');
    await picker(page).getByRole('button', { name: 'Close saved cities' }).click();
    await picker(page).waitFor({ state: 'detached' });
    assert.equal(await isFocused(cityButton(page)), true);
    await openPicker(page);
    assert.equal(await filterBox(page).inputValue(), '');
    assert.equal(await pickerRows(page).count(), 3);
  });
});

test('picker: arrows, Home and End move among rows, ArrowUp on the first row reaches the filter, Tab and Shift+Tab never leave', async () => {
  await withFixture(PANEL, 'picker-nav', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await openPicker(page);
    assert.equal(await isFocused(pickerRow(page, 'Seattle')), true);
    await page.keyboard.press('ArrowDown');
    assert.equal(await isFocused(pickerRow(page, 'Tokyo')), true);
    await page.keyboard.press('ArrowDown');
    assert.equal(await isFocused(pickerRow(page, 'London')), true);
    await page.keyboard.press('ArrowDown');
    assert.equal(await isFocused(pickerRow(page, 'London')), true, 'clamped at the last row');
    await page.keyboard.press('Home');
    assert.equal(await isFocused(pickerRow(page, 'Seattle')), true);
    await page.keyboard.press('End');
    assert.equal(await isFocused(pickerRow(page, 'London')), true);
    await page.keyboard.press('ArrowUp');
    assert.equal(await isFocused(pickerRow(page, 'Tokyo')), true);
    await page.keyboard.press('Home');
    await page.keyboard.press('ArrowUp');
    assert.equal(await isFocused(filterBox(page)), true, 'ArrowUp on the first row goes to the filter');

    // keys that are shortcuts elsewhere do nothing while the picker is open
    await pickerRow(page, 'Seattle').focus();
    await page.keyboard.press(']');
    await page.keyboard.press('[');
    await page.keyboard.press('2');
    await settle(page, 150);
    assert.equal((await calls(page, 'save_weather_state')).length, 0, 'brackets are no-ops while open');
    await expectSelected(page, /^Weather/);

    const inside = () => page.evaluate(() => !!document.activeElement?.closest('[role="dialog"][aria-label="Saved cities"]'));
    for (let step = 0; step < 30; step += 1) {
      await page.keyboard.press('Tab');
      assert.equal(await inside(), true, `Tab ${step} stays inside the picker`);
    }
    for (let step = 0; step < 30; step += 1) {
      await page.keyboard.press('Shift+Tab');
      assert.equal(await inside(), true, `Shift+Tab ${step} stays inside the picker`);
    }
    // the weather tab behind the scrim is not reachable: the units toggle is inert or hidden
    const reachable = await page.evaluate(() => {
      const units = [...document.querySelectorAll('[role="group"][aria-label="Units"] button')];
      return units.some((button) => !button.closest('[inert]') && button.closest('[aria-hidden="true"]') === null);
    });
    assert.equal(reachable, false, 'the content behind the picker is inert');
  });
});

test('picker: Escape clears the filter first, then closes, never hides the island panel; a second Escape hides it', async () => {
  await withFixture(PANEL, 'picker-escape', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await openPicker(page);
    await filterBox(page).fill('tok');
    await filterBox(page).focus();
    await page.keyboard.press('Escape');
    assert.equal(await filterBox(page).inputValue(), '', 'the first Escape clears the text');
    assert.equal(await picker(page).count(), 1, 'the picker stays open');
    assert.equal(await pickerRows(page).count(), 3);
    await page.keyboard.press('Escape');
    await picker(page).waitFor({ state: 'detached' });
    assert.equal(await isFocused(cityButton(page)), true);
    await settle(page, 100);
    assert.equal((await calls(page, 'hide_island_panel')).length, 0, 'the picker absorbed the Escape');
    await openPicker(page);
    await page.keyboard.press('Escape');
    await picker(page).waitFor({ state: 'detached' });
    assert.equal((await calls(page, 'hide_island_panel')).length, 0, 'Escape on a row closes the picker only');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => window.fixture.calls('hide_island_panel').length === 1);
  });
});

test('picker: a click on the scrim, the Close button, or the current city only close it and save nothing; focus returns each time', async () => {
  await withFixture(PANEL, 'picker-close', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await openPicker(page);
    await page.mouse.click(366, 320);
    await picker(page).waitFor({ state: 'detached' });
    assert.equal(await isFocused(cityButton(page)), true, 'scrim click returns focus');
    await openPicker(page);
    await picker(page).getByRole('button', { name: 'Close saved cities' }).click();
    await picker(page).waitFor({ state: 'detached' });
    assert.equal(await isFocused(cityButton(page)), true, 'Close returns focus');
    await openPicker(page);
    await pickerRow(page, 'Seattle').click();
    await picker(page).waitFor({ state: 'detached' });
    assert.equal(await isFocused(cityButton(page)), true, 'picking the current city returns focus');
    await settle(page, 120);
    assert.equal((await calls(page, 'save_weather_state')).length, 0, 'nothing saved by any of those');
    assert.equal((await calls(page, 'hide_island_panel')).length, 0);
  });
});

test('picker: picking a city by click shows it, saves it, and a later pick of the first city reuses the cache', async () => {
  await withFixture(PANEL, 'picker-pick', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await openPicker(page);
    await pickerRow(page, 'London').click();
    await picker(page).waitFor({ state: 'detached' });
    await cityShown(page, /London/);
    await page.waitForFunction(() => window.fixture.weatherState()?.activeCityId === 'om:2643743');
    assert.equal(await isFocused(cityButton(page)), true);
    await openPicker(page);
    assert.equal(await pickerRow(page, 'London').getAttribute('aria-current'), 'true');
    assert.equal(await isFocused(pickerRow(page, 'London')), true, 'focus starts on the new current row');
    await pickerRow(page, 'Seattle').click();
    await cityShown(page, /Seattle/);
    await settle(page, 150);
    assert.equal((await calls(page, 'weather_forecast')).length, 3, 'one request per city overall');
  });
});

test('picker: "Manage cities…" closes the picker and opens the manager; Done returns focus to the city button', async () => {
  await withFixture(PANEL, 'picker-manage', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    const manager = await openManager(page);
    assert.equal(await picker(page).count(), 0, 'the picker is gone');
    await manager.getByRole('button', { name: 'Done' }).click();
    await manager.waitFor({ state: 'detached' });
    assert.equal(await isFocused(cityButton(page)), true);
  });
});

test('picker: offline forecasts show "Unavailable" rows, no NaN, and the panel stays within 380x600', async () => {
  await withFixture(PANEL, 'picker-offline', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather&forecast=offline`);
    await page.getByTestId('weather-error').waitFor();
    await openPicker(page);
    await page.waitForFunction(() => document.querySelectorAll('[role="dialog"][aria-label="Saved cities"] ul button').length === 3 && [...document.querySelectorAll('[role="dialog"][aria-label="Saved cities"] ul button')].every((b) => /Unavailable/.test(b.textContent)));
    assert.doesNotMatch(await picker(page).innerText(), /NaN|undefined|null/);
  });
});

for (const [label, query, count] of [['3 cities', CITIES, 3], ['10 cities', '?cities=ten', 10]]) {
  test(`picker: with ${label} open at 380x600 nothing overflows, the page does not scroll and the list scrolls inside`, async () => {
    await withFixture(PANEL, `picker-fit-${count}`, VIEWPORT, async ({ page, base }) => {
      await open(page, base, `${query}&tab=weather`);
      await page.getByTestId('weather-temp').waitFor();
      await openPicker(page);
      await page.waitForFunction((n) => window.fixture.calls('weather_forecast').length === n, count);
      await settle(page, 350);
      assert.equal(await pickerRows(page).count(), count);
      const fit = await page.evaluate(() => {
        const root = document.documentElement;
        const sheet = document.querySelector('[role="dialog"][aria-label="Saved cities"]');
        const r = sheet.getBoundingClientRect();
        const list = sheet.querySelector('ul');
        const rows = [...sheet.querySelectorAll('ul button')];
        const wide = rows.filter((b) => b.scrollWidth > b.clientWidth + 1).length;
        const outside = [sheet, ...sheet.querySelectorAll('input, h3, button')].filter((el) => {
          const q = el.getBoundingClientRect();
          return q.width > 0 && (q.right > 380.5 || q.left < -0.5 || q.bottom > 600.5 || q.top < -0.5);
        }).length;
        return {
          rect: [r.left, r.top, r.right, r.bottom], outside, wide,
          vertical: root.scrollHeight > root.clientHeight + 1, horizontal: root.scrollWidth > root.clientWidth + 1,
          sheetOverflowX: sheet.scrollWidth > sheet.clientWidth + 1,
          listScrolls: list.scrollHeight > list.clientHeight + 1,
          bodyScroll: [document.body.scrollHeight > 601, document.body.scrollWidth > 381]
        };
      });
      assert.equal(fit.outside, 0, `controls lie inside the window ${JSON.stringify(fit.rect)}`);
      assert.equal(fit.vertical, false);
      assert.equal(fit.horizontal, false);
      assert.equal(fit.sheetOverflowX, false);
      assert.equal(fit.wide, 0, 'row content does not overflow its button');
      if (count === 10) {
        const tab = await page.evaluate(() => { const panel = document.querySelector('[role="tabpanel"]'); return panel.scrollHeight > panel.clientHeight + 1; });
        assert.equal(tab, false, 'the tab itself does not scroll');
        await page.keyboard.press('End');
        assert.equal(await isFocused(pickerRows(page).last()), true);
        const lastVisible = await pickerRows(page).last().evaluate((el) => { const q = el.getBoundingClientRect(); const s = el.closest('[role="dialog"]').getBoundingClientRect(); return q.bottom <= s.bottom + 1 && q.top >= s.top - 1; });
        assert.equal(lastVisible, true, 'the last row scrolls into view inside the sheet');
      }
      await shot(page, `picker-fit-${count}`);
    });
  });
}

test('picker: under reduced motion the slide-over appears with no running animation', async () => {
  await withFixture(PANEL, 'picker-reduced', { contextOptions: { viewport: { width: 380, height: 600 }, reducedMotion: 'reduce' } }, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await cityButton(page).click();
    await picker(page).waitFor();
    const state = await page.evaluate(async () => {
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const sheet = document.querySelector('[role="dialog"][aria-label="Saved cities"]');
      return {
        running: sheet.getAnimations({ subtree: true }).filter((a) => a.playState === 'running' && a.effect?.getTiming().duration > 0).length,
        left: Math.round(sheet.getBoundingClientRect().left)
      };
    });
    assert.equal(state.running, 0);
    assert.equal(state.left, 0, 'already in place');
  });
});

test('picker: forced colors keep the dialog bordered and the current row distinguishable', async () => {
  await withFixture(PANEL, 'picker-forced', { contextOptions: { viewport: { width: 380, height: 600 }, forcedColors: 'active' } }, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await openPicker(page);
    const styles = await page.evaluate(() => {
      const sheet = document.querySelector('[role="dialog"][aria-label="Saved cities"]');
      const current = sheet.querySelector('[aria-current="true"]');
      const other = [...sheet.querySelectorAll('ul button')].find((b) => b !== current);
      const read = (el) => { const c = getComputedStyle(el); return { border: c.borderTopWidth + c.borderTopStyle, outline: c.outlineStyle, bg: c.backgroundColor }; };
      return { sheet: read(sheet), current: read(current), other: read(other) };
    });
    assert.notEqual(styles.sheet.border, '0pxnone', 'the sheet has an edge in forced colors');
    assert.notDeepEqual(styles.current, styles.other, 'the current row differs from the others without relying on colour alone');
  });
});

// ------------------------------------------------------------------------------------------------ city manager

test('cities: a typed search adds a city, no location control exists, and the new city shows after Done', async () => {
  await withFixture(PANEL, 'cities-add', VIEWPORT, async ({ page, base }) => {
    await open(page, base, '?tab=weather');
    await page.getByRole('button', { name: 'Add a city' }).waitFor();
    assert.equal((await calls(page, 'weather_forecast')).length, 0, 'no city, no request');
    await page.getByRole('button', { name: 'Add a city' }).click();
    const manager = page.getByRole('dialog', { name: 'Manage cities' });
    await manager.waitFor();
    assert.equal(await manager.getAttribute('aria-modal'), 'true');
    const search = manager.getByRole('searchbox', { name: 'Search cities' });
    assert.equal(await isFocused(search), true, 'the search field has focus');
    const everything = await page.evaluate(() => [...document.querySelectorAll('button, input, a, [role="button"]')].map((el) => `${el.getAttribute('aria-label') ?? ''} ${el.getAttribute('title') ?? ''} ${el.textContent}`).join('\n'));
    assert.doesNotMatch(everything, /locat(e|ion)|gps|near me|nearby|current position|detect/i, 'typed cities only');

    await search.pressSequentially('spring', { delay: 40 });
    const result = manager.getByRole('button', { name: 'Add Springfield, Illinois, United States' });
    await result.waitFor();
    assert.equal(await manager.getByRole('button', { name: /^Add Springfield/ }).count(), 3);
    assert.deepEqual(await calls(page, 'weather_search_cities'), [{ query: 'spring' }], 'one debounced request for the final text');
    await result.click();
    await page.waitForFunction(() => window.fixture.weatherState()?.cities?.length === 1);
    assert.equal((await weatherState(page)).cities[0].id, 'om:4250542');
    assert.equal(await manager.getByTestId('weather-saved-row').count(), 1);
    await shot(page, 'cities-manager');
    await manager.getByRole('button', { name: 'Done' }).click();
    await manager.waitFor({ state: 'detached' });
    await page.getByTestId('weather-temp').waitFor();
    assert.match(await page.getByTestId('weather-city').innerText(), /Springfield/);
    assert.equal(await page.evaluate(() => document.activeElement !== document.body && !!document.activeElement.closest('[role="dialog"][aria-label="Island hub"]')), true, 'focus is kept inside the panel (the city button now exists)');
  });
});

test('cities: one character searches nothing and a duplicate is refused with a message', async () => {
  await withFixture(PANEL, 'cities-duplicate', VIEWPORT, async ({ page, base }) => {
    await open(page, base, '?tab=weather&cities=seattle');
    const manager = await openManager(page);
    const search = manager.getByRole('searchbox', { name: 'Search cities' });
    await search.fill('s');
    await settle(page, 450);
    assert.equal((await calls(page, 'weather_search_cities')).length, 0);
    await search.fill('sea');
    await manager.getByRole('button', { name: /^Add Seattle/ }).click();
    await settle(page, 150);
    assert.equal((await calls(page, 'save_weather_state')).length, 0, 'a duplicate is not saved');
    assert.match(await manager.innerText(), /already/i);
    assert.equal(await manager.getByTestId('weather-saved-row').count(), 1);
  });
});

test('cities: the eleventh city is refused with a message that names the limit', async () => {
  await withFixture(PANEL, 'cities-max', VIEWPORT, async ({ page, base }) => {
    await open(page, base, '?tab=weather&cities=ten');
    const manager = await openManager(page);
    assert.equal(await manager.getByTestId('weather-saved-row').count(), 10);
    await manager.getByRole('searchbox', { name: 'Search cities' }).fill('tok');
    await manager.getByRole('button', { name: /^Add Tokyo/ }).click();
    await settle(page, 150);
    assert.equal((await calls(page, 'save_weather_state')).length, 0);
    assert.match(await manager.innerText(), /10|ten|limit|maximum/i);
  });
});

test('cities: reorder, default star and remove with Undo persist through save_weather_state', async () => {
  await withFixture(PANEL, 'cities-edit', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    const manager = await openManager(page);
    await manager.getByRole('button', { name: 'Move London up' }).click();
    await page.waitForFunction(() => window.fixture.weatherState()?.cities?.map((c) => c.name).join() === 'Seattle,London,Tokyo');
    await manager.getByRole('button', { name: 'Set Tokyo as default' }).click();
    await page.waitForFunction(() => window.fixture.weatherState()?.defaultCityId === 'om:1850147');
    assert.equal(await manager.getByRole('button', { name: 'Set Tokyo as default' }).getAttribute('aria-pressed'), 'true');
    await manager.getByRole('button', { name: 'Remove London' }).click();
    await manager.getByText(/Removed London/).waitFor();
    await manager.getByRole('button', { name: 'Undo' }).click();
    await page.waitForFunction(() => window.fixture.weatherState()?.cities?.map((c) => c.name).join() === 'Seattle,London,Tokyo');
    assert.equal(await manager.getByTestId('weather-saved-row').count(), 3);
  });
});

test('cities: Escape closes the sheet before the panel, and Tab never leaves the sheet', async () => {
  await withFixture(PANEL, 'cities-keys', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    const manager = await openManager(page);
    await manager.waitFor();
    const insideSheet = () => page.evaluate(() => !!document.activeElement?.closest('[role="dialog"][aria-label="Manage cities"]'));
    for (let step = 0; step < 40; step += 1) {
      await page.keyboard.press('Tab');
      assert.equal(await insideSheet(), true, `Tab ${step} stays inside the sheet`);
    }
    for (let step = 0; step < 6; step += 1) {
      await page.keyboard.press('Shift+Tab');
      assert.equal(await insideSheet(), true, `Shift+Tab ${step} stays inside the sheet`);
    }
    const search = manager.getByRole('searchbox', { name: 'Search cities' });
    await search.focus();
    await search.pressSequentially('12[]', { delay: 10 });
    assert.equal(await search.inputValue(), '12[]', 'typed text, not shortcuts');
    await expectSelected(page, /^Weather/);
    await search.fill('');
    for (let press = 0; press < 2 && (await manager.count()); press += 1) await page.keyboard.press('Escape');
    await manager.waitFor({ state: 'detached' });
    assert.equal((await calls(page, 'hide_island_panel')).length, 0, 'the sheet absorbed the Escape');
    assert.equal(await isFocused(cityButton(page)), true, 'focus returns to the city button');
    await page.keyboard.press('Escape');
    await page.waitForFunction(() => window.fixture.calls('hide_island_panel').length === 1);
  });
});

// ------------------------------------------------------------------------------------------------ persistence and failures

test('persistence: the last tab and the saved cities survive a reload; the panel opens on the remembered tab', async () => {
  await withFixture(PANEL, 'remember', VIEWPORT, async ({ page, base }) => {
    await open(page, base, '?cities=seattle,tokyo');
    await panelTab(page, /^Weather/).click();
    await expectSelected(page, /^Weather/);
    await page.waitForFunction(() => window.fixture.weatherState()?.lastTab === 'weather');
    await page.reload();
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await expectSelected(page, /^Weather/);
    await page.getByTestId('weather-temp').waitFor();
    assert.equal((await weatherState(page)).cities.length, 2);
    await panelTab(page, /^Media/).click();
    await page.waitForFunction(() => window.fixture.weatherState()?.lastTab === 'media');
    await page.reload();
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await expectSelected(page, /^Media/);
  });
});

test('news tab: opens on the remembered News tab, fetches the feed only there, and persists lastTab through save_weather_state', async () => {
  await withFixture(PANEL, 'news-tab', VIEWPORT, async ({ page, base }) => {
    await open(page, base, '?cities=seattle');
    await dialog(page).waitFor();
    assert.equal((await calls(page, 'news_feed')).length, 0, 'no fetch while another tab is shown');
    await panelTab(page, /^News/).click();
    await expectSelected(page, /^News/);
    await page.getByTestId('island-news').waitFor();
    await page.waitForFunction(() => document.querySelector('[data-testid="island-news"]')?.getAttribute('data-feed-state') === 'ready');
    assert.deepEqual(await calls(page, 'news_feed'), [{ force: false }]);
    await page.waitForFunction(() => window.fixture.weatherState()?.lastTab === 'news');
    await page.reload();
    await page.waitForFunction(() => document.documentElement.dataset.ready === 'true');
    await expectSelected(page, /^News/);
    assert.equal(await dialog(page).getAttribute('data-tab'), 'news');
  });
});

test('news tab: the feed states loading and failed come from the mocked news_feed', async () => {
  await withFixture(PANEL, 'news-states', VIEWPORT, async ({ page, base }) => {
    await open(page, base, '?cities=seattle&tab=news&news=loading');
    await page.waitForFunction(() => document.querySelector('[data-testid="island-news"]')?.getAttribute('data-feed-state') === 'loading');
    await page.evaluate(() => window.fixture.setNews('ok'));
    await page.waitForFunction(() => document.querySelector('[data-testid="island-news"]')?.getAttribute('data-feed-state') === 'ready');
  });
  await withFixture(PANEL, 'news-failed', VIEWPORT, async ({ page, base }) => {
    await open(page, base, '?cities=seattle&tab=news&news=failed');
    await page.waitForFunction(() => document.querySelector('[data-testid="island-news"]')?.getAttribute('data-feed-state') === 'failed');
  });
});

test('failure: offline with no data shows an error card and Retry recovers without inventing numbers', async () => {
  await withFixture(PANEL, 'weather-error', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather&forecast=offline`);
    const card = page.getByTestId('weather-error');
    await card.waitFor();
    assert.equal(await page.getByTestId('weather-temp').count(), 0);
    assert.doesNotMatch(await card.innerText(), /NaN|undefined|\d°/);
    await page.evaluate(() => window.fixture.setForecast('ok'));
    await card.getByRole('button', { name: 'Retry' }).click();
    await page.getByTestId('weather-temp').waitFor();
    assert.equal(await page.getByTestId('weather-error').count(), 0);
  });
});

test('failure: offline with cached data keeps the numbers and shows the Offline banner with its time', async () => {
  await withFixture(PANEL, 'weather-offline', VIEWPORT, async ({ page, base }) => {
    // The page clock is skewed through Date.now only (the staleness rule reads Date.now): 11 minutes later the cache is stale.
    await page.addInitScript(() => {
      const real = Date.now.bind(Date);
      window.__skew = 0;
      Date.now = () => real() + window.__skew;
    });
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await page.evaluate(async () => {
      window.fixture.setForecast('offline');
      window.__skew = 11 * 60_000;
      await window.fixture.closed();
      await window.fixture.open();
    });
    const banner = page.getByTestId('weather-banner');
    await banner.waitFor();
    assert.match((await banner.innerText()).replace(/\s+/g, ' '), /^Offline · showing data from \d{1,2}:\d{2} (AM|PM)/);
    assert.equal((await page.getByTestId('weather-temp').innerText()).trim(), '20°', 'the cached numbers stay');
    await shot(page, 'weather-offline');
  });
});

// ------------------------------------------------------------------------------------------------ motion and colours

test('motion: under reduced motion switching tabs is an instant swap with no running animation', async () => {
  await withFixture(PANEL, 'reduced-motion', { contextOptions: { viewport: { width: 380, height: 600 }, reducedMotion: 'reduce' } }, async ({ page, base }) => {
    await open(page, base, CITIES);
    await dialog(page).waitFor();
    await settle(page, 200);
    const after = await page.evaluate(async () => {
      [...document.querySelectorAll('[role="tablist"][aria-label="Panel"] [role="tab"]')][1].click();
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const panel = document.querySelector('[role="tabpanel"]');
      const style = getComputedStyle(panel);
      return {
        running: document.getAnimations().filter((animation) => animation.playState === 'running' && animation.effect?.getTiming().duration > 0).length,
        opacity: Number(style.opacity),
        transform: style.transform,
        weather: !!document.querySelector('[data-testid="weather-temp"], [data-testid="weather-loading"], [data-testid="weather-empty"]')
      };
    });
    assert.equal(after.running, 0, 'no animation is running two frames after the click');
    assert.equal(after.opacity, 1);
    assert.ok(after.transform === 'none' || after.transform === 'matrix(1, 0, 0, 1, 0, 0)', `no slide offset (${after.transform})`);
    assert.equal(after.weather, true, 'the Weather pane is already there');
  });
});

test('motion: with motion allowed a switch settles on the new tab with no leftover offset', async () => {
  await withFixture(PANEL, 'motion', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await panelTab(page, /^Media/).click();
    await expectSelected(page, /^Media/);
    await settle(page, 500);
    const panel = await page.getByRole('tabpanel').evaluate((el) => {
      const style = getComputedStyle(el);
      return { opacity: Number(style.opacity), transform: style.transform, left: el.getBoundingClientRect().left };
    });
    assert.equal(panel.opacity, 1);
    assert.ok(panel.transform === 'none' || panel.transform === 'matrix(1, 0, 0, 1, 0, 0)', panel.transform);
    assert.ok(Math.abs(panel.left) <= 1, `the pane is back in place (${panel.left})`);
    assert.equal(await page.getByRole('tabpanel').count(), 1, 'the outgoing pane is gone');
  });
});

test('colors: forced colors drops the sky background and keeps weather text in system colors', async () => {
  await withFixture(PANEL, 'weather-forced', { contextOptions: { viewport: { width: 380, height: 600 }, forcedColors: 'active' } }, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    const result = await page.evaluate(() => {
      const probe = document.createElement('i');
      probe.style.color = 'CanvasText';
      document.body.append(probe);
      const canvasText = getComputedStyle(probe).color;
      probe.remove();
      const images = [];
      for (let el = document.querySelector('[data-testid="weather-temp"]'); el && el !== document.documentElement; el = el.parentElement) {
        const style = getComputedStyle(el);
        if (style.backgroundImage !== 'none') images.push(`${el.className}: ${style.backgroundImage.slice(0, 40)}`);
      }
      return { canvasText, temp: getComputedStyle(document.querySelector('[data-testid="weather-temp"]')).color, images };
    });
    assert.deepEqual(result.images, [], 'no gradient or image behind the weather text');
    assert.equal(result.temp, result.canvasText);
  });
});

// Text colour parsed from a computed `rgb()` / `rgba()` string.
const parseColor = (value) => {
  const match = /rgba?\(\s*([\d.]+)[ ,]+([\d.]+)[ ,]+([\d.]+)(?:[ ,/]+([\d.]+))?/.exec(value);
  assert.ok(match, `unparseable colour ${value}`);
  return { rgb: [Number(match[1]), Number(match[2]), Number(match[3])], alpha: match[4] === undefined ? 1 : Number(match[4]) };
};

test('colors: weather text keeps at least 4.5:1 contrast over the condition sky (dark theme)', async () => {
  await withFixture(PANEL, 'weather-contrast', VIEWPORT, async ({ page, base }) => {
    await open(page, base, `${CITIES}&tab=weather`);
    await page.getByTestId('weather-temp').waitFor();
    await settle(page, 600);
    await page.addStyleTag({ content: '*,*::before,*::after{animation:none!important;transition:none!important}' });
    // The pixels right behind each text element: hide the text, screenshot its box, take the worst pixel (lowest contrast).
    for (const id of ['weather-temp', 'weather-condition', 'weather-precip', 'weather-tile-wind', 'weather-tile-uv', 'weather-tile-humidity', 'weather-updated']) {
      const target = page.getByTestId(id);
      const color = parseColor(await target.evaluate((element) => getComputedStyle(element).color));
      const box = await target.boundingBox();
      await target.evaluate((element) => { element.style.visibility = 'hidden'; });
      const backdrop = decodePng(await page.screenshot({ clip: box }));
      await target.evaluate((element) => { element.style.visibility = ''; });
      let worst = Infinity;
      for (let y = 0; y < backdrop.height; y += 2) {
        for (let x = 0; x < backdrop.width; x += 2) {
          const pixel = backdrop.pixel(x, y);
          const blended = pixel.map((channel, index) => color.rgb[index] * color.alpha + channel * (1 - color.alpha));
          const [light, dark] = [luminance(blended), luminance(pixel)].sort((a, b) => b - a);
          worst = Math.min(worst, (light + 0.05) / (dark + 0.05));
        }
      }
      assert.ok(worst >= 4.5, `${id}: worst contrast ${worst.toFixed(2)}:1 is below 4.5:1`);
    }
  });
});
