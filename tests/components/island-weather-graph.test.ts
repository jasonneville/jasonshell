import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { setUiStateClientForTests } from '../../src/lib/uiState';
import { createWeatherHarness, pinDate, stateWith, type WeatherHarness } from '../support/weatherPanelHarness';
import { NOW_MS, SEATTLE, forecastFor } from '../support/weatherFixtures';
import { forecastWithRepeatedHour } from '../support/weatherDst';
import { installPanelObserver, useDefaultWindow, type PanelObserver } from '../support/panelSize';
import IslandPanelSurface from '../../src/components/IslandPanelSurface.svelte';

// The metric carousel and the interactive 24 hour graph of the Weather tab (forecast fixed at 2026-12-07 14:20 Seattle).
// Accessible contract:
//   * tablist "Graph metric": one icon tab per metric named by its label (Temperature, Precipitation, Wind, UV index, Humidity,
//     Air quality, Cloud cover; Air quality only when some hour has an AQI), roving tabindex, aria-controls = the graph block id;
//     ArrowLeft/Right move AND select (no wrap), Home/End jump.
//   * Header row: a heading level 3 with the metric label, a "Previous metric: <label>" button (absent on the first metric) and a
//     "Next metric: <label>" button (absent on the last), with the neighbour's short label as text.
//   * Graph: role="group" aria-roledescription="interactive chart", tabindex 0, name "<Metric>, next 24 hours: <summary>. Left and
//     right arrow keys read each hour; Shift moves 3 hours."; the readout (test id weather-graph-readout) is "<Now|3PM> <read>"; a
//     polite live region repeats the reading. Keys: Left/Right 1 h, Shift 3 h, Home/End, Escape clears (back to "Now"); handled keys
//     are preventDefault-ed, [ and ] are NOT handled (they cycle cities).
//   * The metric resets to Temperature whenever the panel opens and is never persisted.
let h: WeatherHarness;
let ro: PanelObserver;

beforeEach(() => {
  pinDate(NOW_MS);
  useDefaultWindow();
  ro = installPanelObserver();
  h = createWeatherHarness({ weather: stateWith([SEATTLE], { units: 'metric', lastTab: 'weather' }) });
});
afterEach(() => {
  h.stop();
  vi.restoreAllMocks();
  resetStateFeedsForTests();
  setUiStateClientForTests(null);
});

const flat = (value: string | null | undefined) => (value ?? '').replace(/\s+/g, ' ').trim();
const settle = (ms = 30) => new Promise((resolve) => setTimeout(resolve, ms));
const dialog = () => screen.getByRole('dialog', { name: 'Media and weather' });
const tabs = () => within(screen.getByRole('tablist', { name: 'Graph metric' })).getAllByRole('tab');
const tab = (name: string) => screen.getByRole('tab', { name });
const selected = () => tabs().filter((node) => node.getAttribute('aria-selected') === 'true').map((node) => node.getAttribute('aria-label') ?? flat(node.textContent));
const graph = () => screen.getByRole('group', { name: /next 24 hours/ });
const readout = () => flat(screen.getByTestId('weather-graph-readout').textContent);
const liveText = () => [...dialog().querySelectorAll('[aria-live="polite"]')].map((node) => flat(node.textContent)).join(' | ');
const key = (target: Element, name: string, init: KeyboardEventInit = {}) => fireEvent.keyDown(target, { key: name, ...init });

/** Open the panel on Weather. Without `size` the surface uses its fallback (the default 380x600 window, see useDefaultWindow). */
const fire = (width: number, height: number) => {
  expect(ro.observed(), 'the panel root (#island-panel) must be observed with a ResizeObserver').toBeGreaterThan(0);
  ro.fire(width, height);
};

async function ready(size?: [number, number]) {
  render(IslandPanelSurface);
  await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
  await h.events.emit('island-panel:open');
  await screen.findByTestId('weather-temp');
  if (size) fire(...size);
  await screen.findByRole('tablist', { name: 'Graph metric' });
}

describe('metric carousel', () => {
  it('lists seven metric tabs plus the Radar tab (compact) in order, Temperature selected, one tab stop (roving tabindex), each controlling the graph', async () => {
    await ready();
    expect(tabs().map((node) => node.getAttribute('aria-label') ?? flat(node.textContent))).toEqual([
      'Temperature', 'Precipitation', 'Wind', 'UV index', 'Humidity', 'Air quality', 'Cloud cover', 'Radar'
    ]);
    expect(selected()).toEqual(['Temperature']);
    expect(tabs().map((node) => node.tabIndex)).toEqual([0, -1, -1, -1, -1, -1, -1, -1]);
    const controlled = tabs().map((node) => node.getAttribute('aria-controls'));
    expect(new Set(controlled).size).toBe(1);
    expect(document.getElementById(controlled[0]!)).not.toBeNull();
    expect(document.getElementById(controlled[0]!)!.contains(graph())).toBe(true);
  });

  it('has the header: heading with the metric, no previous on the first, a Next button naming its neighbour', async () => {
    await ready();
    expect(screen.getByRole('heading', { level: 3 }).textContent).toContain('Temperature');
    expect(screen.queryByRole('button', { name: /^Previous metric/ })).toBeNull();
    const next = screen.getByRole('button', { name: 'Next metric: Precipitation' });
    expect(flat(next.textContent)).toContain('Precip');
    await fireEvent.click(next);
    await waitFor(() => expect(selected()).toEqual(['Precipitation']));
    expect(screen.getByRole('heading', { level: 3 }).textContent).toContain('Precipitation');
    const previous = screen.getByRole('button', { name: 'Previous metric: Temperature' });
    expect(flat(previous.textContent)).toContain('Temp');
    expect(screen.getByRole('button', { name: 'Next metric: Wind' })).toBeTruthy();
  });

  it('does not wrap: the last metric has no Next, the first has no Previous', async () => {
    await ready();
    await fireEvent.click(tab('Cloud cover'));
    await waitFor(() => expect(selected()).toEqual(['Cloud cover']));
    expect(screen.queryByRole('button', { name: /^Next metric/ })).toBeNull();
    expect(screen.getByRole('button', { name: 'Previous metric: Air quality' })).toBeTruthy();
    await fireEvent.click(tab('Temperature'));
    await waitFor(() => expect(screen.queryByRole('button', { name: /^Previous metric/ })).toBeNull());
  });

  it('arrow keys move and select, Home and End jump, focus follows, no wrap', async () => {
    await ready();
    tab('Temperature').focus();
    await key(tab('Temperature'), 'ArrowLeft');
    expect(selected()).toEqual(['Temperature']);
    await key(tab('Temperature'), 'ArrowRight');
    await waitFor(() => expect(selected()).toEqual(['Precipitation']));
    expect(document.activeElement).toBe(tab('Precipitation'));
    expect(tab('Precipitation').tabIndex).toBe(0);
    expect(tab('Temperature').tabIndex).toBe(-1);
    await key(tab('Precipitation'), 'End');
    await waitFor(() => expect(selected()).toEqual(['Radar']));
    await key(tab('Radar'), 'ArrowRight');
    expect(selected()).toEqual(['Radar']);
    await key(tab('Radar'), 'Home');
    await waitFor(() => expect(selected()).toEqual(['Temperature']));
  });

  it('keys handled by the metric tablist do not switch the Media / Weather carousel', async () => {
    await ready();
    tab('Temperature').focus();
    for (const name of ['ArrowRight', 'ArrowRight', 'Home', 'End', 'ArrowLeft']) await key(document.activeElement!, name);
    expect(screen.getByRole('tab', { name: /^Weather/, selected: true })).toBeTruthy();
  });

  it('the graph and its name follow the selected metric', async () => {
    await ready();
    await fireEvent.click(tab('Precipitation'));
    await waitFor(() => expect(graph().getAttribute('aria-label')).toBe('Precipitation, next 24 hours: chance peaks 70%, about 3 mm in total. Left and right arrow keys read each hour; Shift moves 3 hours.'));
    await fireEvent.click(tab('Wind'));
    await waitFor(() => expect(graph().getAttribute('aria-label')).toMatch(/^Wind, next 24 hours: wind up to 19 km\/h, gusts to 29\./));
    await fireEvent.click(tab('UV index'));
    await waitFor(() => expect(graph().getAttribute('aria-label')).toMatch(/^UV index, next 24 hours: UV peaks 4, Moderate\./));
    await fireEvent.click(tab('Humidity'));
    await waitFor(() => expect(graph().getAttribute('aria-label')).toMatch(/^Humidity, next 24 hours: humidity 55 to 64%\./));
    await fireEvent.click(tab('Air quality'));
    await waitFor(() => expect(graph().getAttribute('aria-label')).toMatch(/^Air quality, next 24 hours: US AQI up to 64\./));
    await fireEvent.click(tab('Cloud cover'));
    await waitFor(() => expect(graph().getAttribute('aria-label')).toMatch(/^Cloud cover, next 24 hours: cloud 0 to 92%\./));
  });

  it('wind draws a direction arrow every 3 hours; the other metrics draw none', async () => {
    await ready();
    await fireEvent.click(tab('Wind'));
    await waitFor(() => expect(graph().querySelectorAll('[data-wind-arrow]')).toHaveLength(8));
    await fireEvent.click(tab('Temperature'));
    await waitFor(() => expect(graph().querySelectorAll('[data-wind-arrow]')).toHaveLength(0));
  });

  it('UV and air quality bars carry their threshold labels', async () => {
    await ready();
    await fireEvent.click(tab('UV index'));
    await waitFor(() => expect(flat(graph().textContent)).toContain('Moderate'));
    await fireEvent.click(tab('Air quality'));
    await waitFor(() => expect(flat(graph().textContent)).toContain('Moderate'));
  });

  it('resets to Temperature when the panel is opened again and is never saved', async () => {
    await ready();
    await fireEvent.click(tab('Wind'));
    await waitFor(() => expect(selected()).toEqual(['Wind']));
    await h.events.emit('island-panel:closed');
    await h.events.emit('island-panel:open');
    await screen.findByRole('tablist', { name: 'Graph metric' });
    await waitFor(() => expect(selected()).toEqual(['Temperature']));
    expect(h.calls('save_weather_state'), 'the metric is UI state only').toHaveLength(0);
  });

  it('shows Fahrenheit, mph and inches when the units are imperial', async () => {
    h.seed(stateWith([SEATTLE], { units: 'imperial', lastTab: 'weather' }));
    await ready();
    expect(graph().getAttribute('aria-label')).toMatch(/^Temperature, next 24 hours: from 68° now, high 70°, low 50°\./);
    await fireEvent.click(tab('Wind'));
    await waitFor(() => expect(graph().getAttribute('aria-label')).toMatch(/wind up to 12 mph, gusts to 18/));
    await fireEvent.click(tab('Precipitation'));
    await waitFor(() => expect(graph().getAttribute('aria-label')).toMatch(/about 0\.1 in/));
  });
});

describe('graph readout and keyboard', () => {
  it('starts on the current hour: "Now" with the temperature, feels like and condition', async () => {
    await ready();
    expect(readout()).toBe('Now 20° · Feels 18° · Rain');
  });

  it('is one tab stop with a polite live region', async () => {
    await ready();
    expect(graph().tabIndex).toBe(0);
    expect(dialog().querySelector('[aria-live="polite"]')).not.toBeNull();
  });

  it('ArrowRight / ArrowLeft read the next / previous hour and are not left to scroll the page', async () => {
    await ready();
    graph().focus();
    expect(await key(graph(), 'ArrowRight'), 'preventDefault was called').toBe(false);
    await waitFor(() => expect(readout()).toBe('3PM 21° · Feels 19° · Rain'));
    await waitFor(() => expect(liveText()).toContain('21° · Feels 19° · Rain')); // the live region settles after a short debounce
    await key(graph(), 'ArrowRight');
    await waitFor(() => expect(readout()).toBe('4PM 21° · Feels 19° · Rain'));
    await key(graph(), 'ArrowLeft');
    await waitFor(() => expect(readout()).toBe('3PM 21° · Feels 19° · Rain'));
    await key(graph(), 'ArrowLeft');
    await waitFor(() => expect(readout()).toBe('Now 20° · Feels 18° · Rain'));
    await key(graph(), 'ArrowLeft');
    expect(readout(), 'clamped at the first hour').toBe('Now 20° · Feels 18° · Rain');
  });

  it('Shift moves 3 hours, End the last hour (tomorrow 1PM), Home the first, and the end clamps', async () => {
    await ready();
    await key(graph(), 'ArrowRight', { shiftKey: true });
    await waitFor(() => expect(readout()).toBe('5PM 20° · Feels 18° · Cloudy'));
    await key(graph(), 'End');
    await waitFor(() => expect(readout()).toBe('1PM 10° · Feels 8° · Cloudy'));
    await key(graph(), 'ArrowRight');
    await key(graph(), 'ArrowRight', { shiftKey: true });
    expect(readout()).toBe('1PM 10° · Feels 8° · Cloudy');
    await key(graph(), 'Home');
    await waitFor(() => expect(readout()).toBe('Now 20° · Feels 18° · Rain'));
  });

  it('Escape clears the cursor (readout back to Now) and the next arrow starts again from the first hour', async () => {
    await ready();
    await key(graph(), 'ArrowRight', { shiftKey: true });
    await waitFor(() => expect(readout()).toMatch(/^5PM/));
    await key(graph(), 'Escape');
    await waitFor(() => expect(readout()).toBe('Now 20° · Feels 18° · Rain'));
    await key(graph(), 'ArrowRight');
    await waitFor(() => expect(readout()).toMatch(/^3PM/));
  });

  it('[ and ] are not handled by the graph (they cycle cities)', async () => {
    await ready();
    expect(await key(graph(), '[')).toBe(true);
    expect(await key(graph(), ']')).toBe(true);
    expect(readout()).toBe('Now 20° · Feels 18° · Rain');
  });

  it('reads each metric: precipitation, wind, UV, humidity (with the gap at hour 5), air quality and cloud', async () => {
    await ready();
    await fireEvent.click(tab('Precipitation'));
    await waitFor(() => expect(readout()).toBe('Now 70% chance · 0.8 mm'));
    await key(graph(), 'ArrowRight');
    await waitFor(() => expect(readout()).toBe('3PM 70% chance · 2.4 mm'));
    await fireEvent.click(tab('Wind'));
    await waitFor(() => expect(readout()).toMatch(/^3PM 15 km\/h · gusts 25 · from SW$/));
    await fireEvent.click(tab('UV index'));
    await waitFor(() => expect(readout()).toBe('3PM UV 3 · Moderate'));
    await fireEvent.click(tab('Humidity'));
    await waitFor(() => expect(readout()).toBe('3PM 56% relative humidity'));
    await key(graph(), 'ArrowRight', { shiftKey: true });
    await key(graph(), 'ArrowRight');
    await waitFor(() => expect(readout()).toMatch(/^7PM .*unavailable/i));
    expect(readout()).not.toMatch(/NaN|undefined|null/);
    await fireEvent.click(tab('Air quality'));
    await waitFor(() => expect(readout()).toMatch(/^7PM US AQI 46 · Good$/));
    await fireEvent.click(tab('Cloud cover'));
    await waitFor(() => expect(readout()).toMatch(/^7PM .*unavailable/i));
  });

  it('keeps the chosen hour when the metric changes', async () => {
    await ready();
    await key(graph(), 'ArrowRight', { shiftKey: true });
    await waitFor(() => expect(readout()).toMatch(/^5PM/));
    await fireEvent.click(tab('Precipitation'));
    await waitFor(() => expect(readout()).toMatch(/^5PM 10% chance/));
  });

  it('draws the axis with "Now" and a label every 6 hours at the compact graph width, every 4 at medium, every 3 when wide', async () => {
    await ready();
    const labels = () => flat(graph().querySelector('svg')!.textContent);
    expect(labels()).toContain('Now');
    expect(labels()).toContain('8PM'); // hour 6
    expect(labels()).not.toContain('5PM'); // hour 3
    expect(labels()).not.toContain('6PM'); // hour 4
    fire(558, 698);
    await waitFor(() => expect(labels()).toContain('6PM')); // hour 4 at "every 4"
    expect(labels()).not.toContain('5PM');
    fire(758, 898);
    await waitFor(() => expect(graph().querySelector('svg')!.getAttribute('viewBox')).toBe('0 0 373 281'));
  });

  it('with a graph wide enough shows the next-day label at midnight (>= 520 px wide)', async () => {
    await ready([558, 698]);
    await waitFor(() => expect(graph().querySelector('svg')!.getAttribute('viewBox')).toBe('0 0 526 144'));
    // 14:00 + 10 h = midnight: the divider names the next day (Tue).
    expect(flat(graph().querySelector('svg')!.textContent)).toContain('Tue');
    fire(378, 598);
    await waitFor(() => expect(graph().querySelector('svg')!.getAttribute('viewBox')).toBe('0 0 346 104'));
    expect(flat(graph().querySelector('svg')!.textContent)).not.toContain('Tue');
  });
});

describe('graph data edge cases', () => {
  it('a forecast without air quality has six metric tabs plus Radar and no AQI graph', async () => {
    h.onForecast(() => forecastFor({ aqi: null }));
    await ready();
    expect(tabs()).toHaveLength(7);
    expect(screen.queryByRole('tab', { name: 'Air quality' })).toBeNull();
    await fireEvent.click(tab('Cloud cover'));
    expect(screen.queryByRole('button', { name: /^Next metric/ })).toBeNull();
  });

  it('hostile hourly numbers never reach the page as NaN, Infinity or undefined, on any metric', async () => {
    h.onForecast(() => {
      const wire = forecastFor();
      Object.assign(wire.hourly[3], { tempC: 21, feelsC: Number.NaN, windKmh: Number.POSITIVE_INFINITY, gustKmh: 'x', uv: Number.NaN, humidity: Number.NaN, cloud: 'x', aqi: Number.NaN, precipMm: Number.NaN });
      return wire;
    });
    await ready();
    for (const name of ['Temperature', 'Precipitation', 'Wind', 'UV index', 'Humidity', 'Cloud cover']) {
      await fireEvent.click(tab(name));
      await waitFor(() => expect(selected()).toEqual([name]));
      for (let step = 0; step < 4; step += 1) await key(graph(), 'ArrowRight');
      await settle(10);
      expect(dialog().textContent, name).not.toMatch(/NaN|Infinity|undefined/);
      expect(dialog().querySelector('svg [d*="NaN"], svg [points*="NaN"], svg [x*="NaN"], svg [y*="NaN"], svg [cx*="NaN"], svg [cy*="NaN"], svg [height*="NaN"], svg [width*="NaN"]'), name).toBeNull();
    }
  });

  it('a short hourly list (only 3 hours) still renders a graph without throwing', async () => {
    h.onForecast(() => { const wire = forecastFor(); wire.hourly = wire.hourly.slice(0, 3); return wire; });
    await ready();
    expect(graph()).toBeTruthy();
    await key(graph(), 'End');
    expect(dialog().textContent).not.toMatch(/NaN|undefined/);
  });
});

describe('focus after stepping the metric carousel', () => {
  const insideDialog = () => document.activeElement !== document.body && dialog().contains(document.activeElement);
  const focusOk = (name: string) => {
    const active = document.activeElement as HTMLElement;
    expect(insideDialog(), `${name}: focus must not fall back to body`).toBe(true);
    const label = active.getAttribute('aria-label') ?? '';
    expect(/^(Previous|Next) metric/.test(label) || active.getAttribute('role') === 'tab', `${name}: focus on a step button or a tab, got "${label}"`).toBe(true);
  };

  it('Next metric up to the last metric keeps focus inside the carousel', async () => {
    await ready();
    for (let step = 0; step < 6; step += 1) {
      const next = screen.getByRole('button', { name: /^Next metric/ });
      next.focus();
      await fireEvent.click(next);
      await waitFor(() => expect(selected()).toHaveLength(1));
      await settle(10);
      focusOk(`step ${step + 1}`);
    }
    expect(selected()).toEqual(['Cloud cover']);
    expect(screen.queryByRole('button', { name: /^Next metric/ })).toBeNull();
    focusOk('last metric');
  });

  it('Previous metric down to the first metric keeps focus inside the carousel', async () => {
    await ready();
    await fireEvent.click(tab('Cloud cover'));
    await waitFor(() => expect(selected()).toEqual(['Cloud cover']));
    for (let step = 0; step < 6; step += 1) {
      const previous = screen.getByRole('button', { name: /^Previous metric/ });
      previous.focus();
      await fireEvent.click(previous);
      await waitFor(() => expect(selected()).toHaveLength(1));
      await settle(10);
      focusOk(`step ${step + 1}`);
    }
    expect(selected()).toEqual(['Temperature']);
    expect(screen.queryByRole('button', { name: /^Previous metric/ })).toBeNull();
    focusOk('first metric');
  });
});

describe('graph live region', () => {
  /** Records every distinct text the polite regions take. */
  function watchAnnouncements() {
    const texts: string[] = [];
    const record = () => { const now = liveText(); if (now !== texts.at(-1)) texts.push(now); };
    record();
    const observer = new MutationObserver(record);
    observer.observe(dialog(), { subtree: true, childList: true, characterData: true });
    return { texts, stop: () => observer.disconnect() };
  }

  it('five quick ArrowRight presses give one settled announcement, while the readout follows every step', async () => {
    await ready();
    graph().focus();
    const watch = watchAnnouncements();
    const expected = ['21° · Feels 19°', '21° · Feels 19°', '20° · Feels 18°', '19° · Feels 17°', '18° · Feels 16°'];
    for (const reading of expected) {
      await key(graph(), 'ArrowRight');
      expect(readout()).toContain(reading);
    }
    await settle(500);
    watch.stop();
    const changes = watch.texts.slice(1);
    expect(changes, `announcements: ${JSON.stringify(watch.texts)}`).toHaveLength(1);
    expect(changes[0]).toContain('18° · Feels 16° · Cloudy');
  });

  it('pressing Home twice announces once, not again', async () => {
    await ready();
    graph().focus();
    await key(graph(), 'End');
    await settle(400);
    const watch = watchAnnouncements();
    await key(graph(), 'Home');
    await settle(400);
    const afterFirst = watch.texts.length;
    await key(graph(), 'Home');
    await settle(400);
    watch.stop();
    expect(afterFirst).toBe(2);
    expect(watch.texts.length, `announcements: ${JSON.stringify(watch.texts)}`).toBe(afterFirst);
    expect(readout()).toBe('Now 20° · Feels 18° · Rain');
  });
});

describe('repeated local hour (DST fall-back)', () => {
  it('renders every hour of the strip and the graph without an error', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
    h.onForecast(() => forecastWithRepeatedHour(3));
    await ready([700, 700]);
    const items = within(await screen.findByRole('list', { name: 'Next 8 hours' })).getAllByRole('listitem');
    expect(items).toHaveLength(8);
    expect(items.map((item) => flat(item.textContent)).join(' ')).not.toMatch(/NaN|undefined/);
    await key(graph(), 'End');
    expect(readout()).toMatch(/10° · Feels 8°/);
    expect(errors.mock.calls.map((call) => String(call[0]))).toEqual([]);
  });
});
