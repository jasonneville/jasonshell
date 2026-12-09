import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { computeAccessibleName } from 'dom-accessibility-api';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { setUiStateClientForTests, uiState } from '../../src/lib/uiState';
import { createWeatherHarness, media, pinDate, stateWith, type WeatherHarness } from '../support/weatherPanelHarness';
import { LONDON, NOW_MS, SEATTLE, SPRINGFIELD_IL, TOKYO, forecastFor, weatherFailure } from '../support/weatherFixtures';
import IslandPanelSurface from '../../src/components/IslandPanelSurface.svelte';
import { installPanelObserver, useDefaultWindow, type PanelObserver } from '../support/panelSize';

// Weather tab of the island panel (window `island-panel`), forecast fixed at 2026-12-07 14:20 Seattle (UTC-8).
// Test ids the surface must provide (everything else is found by role / accessible name):
//   weather-city (hero city line: "★ " when default, city label, "· 2:20 PM" local time), weather-temp, weather-condition
//   ("Rain · Feels 18° · H 22° L 12°"), weather-precip (headline) + 4x weather-precip-bar, weather-day x5 (name, icon, low,
//   range bar, high), weather-tile-wind / -uv / -sun / -humidity, weather-updated, weather-banner (stale data notice),
//   weather-error (error card with a "Retry" button), weather-loading (skeleton), weather-empty (no cities, "Add a city").
// Roles: img "Temperature next 12 hours, from 20° to 13°"; the hero city button (aria-haspopup="dialog", name "<label>. Change
// city") opens dialog "Saved cities" (searchbox "Filter saved cities", buttons "Close saved cities" and "Manage cities…", one row
// button per city with aria-current on the shown one; test id weather-city-scrim for the backdrop); "Retry"; unit buttons "°C" /
// "°F" (aria-pressed) in a group named "Units". The pager (Previous / Next city, dot tablist) and the footer "Cities" button
// (while cities exist) are gone. Commands: weather_forecast { latitude, longitude }, save_weather_state { value, expectedRevision }.
let h: WeatherHarness;

beforeEach(() => {
  useDefaultWindow(); // jsdom reports 1024x768: pin the default 380x600 flyout as the fallback panel size
  pinDate(NOW_MS);
  h = createWeatherHarness({ weather: stateWith([SEATTLE], { units: 'metric', lastTab: 'weather' }) });
});
afterEach(() => {
  h.stop();
  vi.restoreAllMocks();
  resetStateFeedsForTests();
  setUiStateClientForTests(null);
});

const flat = (text: string | null | undefined) => (text ?? '').replace(/\s+/g, ' ').trim();
const tid = (id: string) => screen.getByTestId(id);
const text = (id: string) => flat(tid(id).textContent);
const settle = (ms = 40) => new Promise((resolve) => setTimeout(resolve, ms));
const forecasts = () => h.calls('weather_forecast');
const saves = () => h.calls('save_weather_state');
const dialog = () => screen.getByRole('dialog', { name: 'Media and weather' });
const cityTabs = () => within(screen.getByRole('tablist', { name: 'Saved cities' })).getAllByRole('tab');

async function open(frames: { media?: unknown } = {}) {
  if (frames.media !== undefined) h.server.publish('media', frames.media);
  await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
  const view = render(IslandPanelSurface);
  await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
  await h.events.emit('island-panel:open');
  return view;
}
const ready = async () => { await open(); await screen.findByTestId('weather-temp'); };

describe('forecast rendering', () => {
  it('asks Rust for exactly the active city coordinates, once, when the panel opens on Weather', async () => {
    await ready();
    expect(forecasts()).toEqual([{ latitude: SEATTLE.latitude, longitude: SEATTLE.longitude }]);
  });

  it('shows the hero: city and local time, big temperature, condition, feels like and the day range', async () => {
    await ready();
    expect(text('weather-city')).toContain('Seattle');
    expect(text('weather-city')).toContain('2:20 PM');
    expect(text('weather-temp')).toBe('20°');
    expect(text('weather-condition')).toBe('Rain · Feels 18° · H 22° L 12°');
    expect(screen.getByRole('heading', { level: 2 }).textContent).toContain('20°');
  });

  it('shows the precipitation headline with a four bar mini chart', async () => {
    await ready();
    expect(text('weather-precip')).toContain('Rain stops in ~25 min');
    expect(screen.getAllByTestId('weather-precip-bar')).toHaveLength(4);
  });

  it('a light drizzle (code 51, 0.05 mm per slot) is wet: "Drizzle continuing for the next hour", never "No rain expected"', async () => {
    h.onForecast(() => forecastFor({ current: { weatherCode: 51 }, minutely: [0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05, 0.05] }));
    await ready();
    expect(text('weather-precip')).toContain('Drizzle continuing for the next hour');
    expect(text('weather-precip')).not.toContain('No rain expected');
    expect(dialog().textContent).not.toContain('No rain expected');
  });

  it('a dry forecast still says "No rain expected in the next hour"', async () => {
    h.onForecast(() => forecastFor({ current: { weatherCode: 0 }, minutely: [0, 0, 0, 0, 0, 0, 0, 0] }));
    await ready();
    expect(text('weather-precip')).toContain('No rain expected in the next hour');
  });

  it('snow now with snowfall for the hour says "Snow continuing for the next hour"', async () => {
    h.onForecast(() => forecastFor({ current: { weatherCode: 71 }, minutely: [0.2, 0.2, 0.2, 0.2, 0.2, 0.2, 0.2, 0.2] }));
    await ready();
    expect(text('weather-precip')).toContain('Snow continuing for the next hour');
  });

  it('replaces the 12 hour curve with the interactive 24 hour graph (temperature first, a labelled keyboard group)', async () => {
    await ready();
    expect(screen.queryAllByRole('img', { name: /^Temperature next 12 hours/ }).length, 'the 12 hour curve is gone').toBe(0);
    const graph = screen.queryByRole('group', { name: /^Temperature, next 24 hours: / });
    expect(graph !== null, 'a group named "Temperature, next 24 hours: ..."').toBe(true);
    if (!graph) return;
    expect(graph.getAttribute('aria-roledescription')).toBe('interactive chart');
    expect(graph.getAttribute('aria-label')).toBe('Temperature, next 24 hours: from 20° now, high 21°, low 10°. Left and right arrow keys read each hour; Shift moves 3 hours.');
    expect(graph.tabIndex).toBe(0);
    expect(graph.querySelector('svg')).not.toBeNull();
    expect(flat(graph.textContent)).toContain('Now');
    expect(screen.getByRole('heading', { level: 3 }).textContent).toContain('Temperature');
  });

  it('lists five daily rows with name, low and high, and a now-dot only on today', async () => {
    await ready();
    const rows = screen.getAllByTestId('weather-day');
    expect(rows).toHaveLength(5);
    expect(flat(rows[0].textContent)).toMatch(/^(Today|Mon)/);
    expect(flat(rows[0].textContent)).toContain('12°');
    expect(flat(rows[0].textContent)).toContain('22°');
    expect(flat(rows[1].textContent)).toMatch(/^Tue/);
    expect(flat(rows[1].textContent)).toContain('9°');
    expect(flat(rows[1].textContent)).toContain('15°');
    expect(flat(rows[4].textContent)).toMatch(/^Fri/);
    expect(flat(rows[4].textContent)).toContain('10°');
    expect(flat(rows[4].textContent)).toContain('14°');
    expect(rows.map((row) => flat(row.textContent)).join(' ')).not.toContain('-2°');
    expect(rows.filter((row) => row.querySelector('[data-now-dot]'))).toEqual([rows[0]]);
  });

  it('shows the four tiles: wind with compass and gusts, UV with its label, the sunset countdown, humidity with AQI', async () => {
    await ready();
    const wind = text('weather-tile-wind');
    expect(wind).toContain('Wind');
    expect(wind).toContain('14 km/h');
    expect(wind).toContain('SW');
    expect(wind).toContain('gusts 24');
    const uv = text('weather-tile-uv');
    expect(uv).toContain('UV');
    expect(uv).toContain('4');
    expect(uv).toContain('Moderate');
    const sun = text('weather-tile-sun');
    expect(sun).toContain('Sunset');
    expect(sun).toContain('4:18 PM');
    expect(sun).toContain('in 1 h 58 m');
    const humidity = text('weather-tile-humidity');
    expect(humidity).toContain('Humidity');
    expect(humidity).toContain('55%');
    expect(humidity).toContain('AQI 41 Good');
  });

  it('before sunrise and after sunset the sun tile shows the sunrise instead', async () => {
    h.onForecast(() => forecastFor({ sunset: '13:00' }));
    await ready();
    expect(text('weather-tile-sun')).toContain('Sunrise');
    expect(text('weather-tile-sun')).toContain('7:46 AM');
    expect(text('weather-tile-sun')).toContain('Sunset 1:00 PM');
  });

  it('leaves AQI out of the humidity tile when the air quality service had none', async () => {
    h.onForecast(() => forecastFor({ aqi: null }));
    await ready();
    expect(text('weather-tile-humidity')).toContain('55%');
    expect(text('weather-tile-humidity')).not.toContain('AQI');
    expect(tid('weather-tile-humidity').textContent).not.toMatch(/NaN|undefined|null/);
  });

  it('shows "Updated just now" for fresh data', async () => {
    await ready();
    expect(text('weather-updated')).toBe('Updated just now');
  });

  it('the data age drives the footer text', async () => {
    h.onForecast(() => forecastFor({ ageMs: 3 * 60_000 }));
    await ready();
    expect(text('weather-updated')).toBe('Updated 3 min ago');
  });

  it('renders hostile city text as text, never as markup', async () => {
    const evil = { ...SEATTLE, name: '<img src=x onerror="window.__pwn=1">', admin1: '<b id="pwn">x</b>' };
    h.seed(stateWith([evil], { units: 'metric', lastTab: 'weather' }));
    await ready();
    expect(document.getElementById('pwn')).toBeNull();
    expect(dialog().querySelector('img[src="x"]')).toBeNull();
    expect((window as unknown as { __pwn?: number }).__pwn).toBeUndefined();
    expect(text('weather-city')).toContain('<img src=x');
  });

  it('never renders NaN, undefined or null for a sparse forecast', async () => {
    h.onForecast(() => forecastFor({ minutely: [], current: { gustKmh: Number.NaN } as never }));
    await open();
    await settle(150);
    expect(dialog().textContent).not.toMatch(/NaN|undefined|\bnull\b/);
    expect(within(dialog()).getByRole('tab', { name: /^Media/ })).toBeTruthy();
  });
});

describe('units', () => {
  it('imperial converts every temperature, the wind and the gusts', async () => {
    h.seed(stateWith([SEATTLE], { units: 'imperial', lastTab: 'weather' }));
    await ready();
    expect(text('weather-temp')).toBe('68°');
    expect(text('weather-condition')).toBe('Rain · Feels 64° · H 72° L 54°');
    expect(text('weather-tile-wind')).toContain('9 mph');
    expect(text('weather-tile-wind')).toContain('gusts 15');
    expect(screen.getByRole('group', { name: /^Temperature, next 24 hours/ }).getAttribute('aria-label')).toMatch(/^Temperature, next 24 hours: from 68° now, high 70°, low 50°\./);
  });

  it('the group shows the active unit with aria-pressed, and a click saves it through save_weather_state', async () => {
    await ready();
    const units = within(screen.getByRole('group', { name: 'Units' }));
    expect(units.getByRole('button', { name: '°C' }).getAttribute('aria-pressed')).toBe('true');
    expect(units.getByRole('button', { name: '°F' }).getAttribute('aria-pressed')).toBe('false');
    const revision = h.revision();
    await fireEvent.click(units.getByRole('button', { name: '°F' }));
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(saves()[0].expectedRevision).toBe(revision);
    expect(saves()[0].value).toEqual({ ...stateWith([SEATTLE], { units: 'imperial', lastTab: 'weather' }), activeCityId: saves()[0].value.activeCityId });
    await waitFor(() => expect(text('weather-temp')).toBe('68°'));
    expect(units.getByRole('button', { name: '°F' }).getAttribute('aria-pressed')).toBe('true');
    expect(units.getByRole('button', { name: '°C' }).getAttribute('aria-pressed')).toBe('false');
    expect(forecasts(), 'a unit change reformats, it does not refetch').toHaveLength(1);
    expect(h.calls('save_ui_state')).toHaveLength(0);
  });

  it('clicking the already active unit saves nothing', async () => {
    await ready();
    await fireEvent.click(within(screen.getByRole('group', { name: 'Units' })).getByRole('button', { name: '°C' }));
    await settle(80);
    expect(saves()).toHaveLength(0);
  });

  it('a failing save is caught and logged and the panel keeps working', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    await ready();
    h.failSave({ code: 'io', message: 'disk full' });
    await fireEvent.click(within(screen.getByRole('group', { name: 'Units' })).getByRole('button', { name: '°F' }));
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(dialog()).toBeTruthy();
    expect(text('weather-temp')).toMatch(/^(20|68)°$/);
  });
});

describe('city picker (V3 slide-over)', () => {
  const three = (over: Partial<ReturnType<typeof stateWith>> = {}) =>
    h.seed(stateWith([SEATTLE, TOKYO, LONDON], { units: 'metric', lastTab: 'weather', defaultCityId: TOKYO.id, activeCityId: SEATTLE.id, ...over }));
  const cityButton = () => within(tid('weather-city')).getByRole('button', { name: /Change city/ }) as HTMLButtonElement;
  const picker = () => screen.getByRole('dialog', { name: 'Saved cities' });
  const pickerGone = () => expect(screen.queryByRole('dialog', { name: 'Saved cities' })).toBeNull();
  const filter = () => within(picker()).getByRole('searchbox', { name: 'Filter saved cities' }) as HTMLInputElement;
  const rowButtons = () => within(within(picker()).getByRole('list')).getAllByRole('button') as HTMLButtonElement[];
  const rowNames = () => rowButtons().map((row) => flat(computeAccessibleName(row)));
  const rowOf = (name: string) => rowButtons().find((row) => flat(computeAccessibleName(row)).startsWith(name))!;
  const key = (target: Element, k: string, init: KeyboardEventInit = {}) => fireEvent.keyDown(target, { key: k, ...init });
  const type = (value: string) => fireEvent.input(filter(), { target: { value } });
  const hides = () => h.ipc.callsOf('hide_island_panel' as never);
  const openPicker = async () => {
    await fireEvent.click(cityButton());
    await screen.findByRole('dialog', { name: 'Saved cities' });
  };
  const readyThree = async () => { three(); await ready(); await openPicker(); await waitFor(() => expect(forecasts()).toHaveLength(3)); };

  describe('replaces the pager', () => {
    it('the main view has no Previous / Next buttons, no dot tablist and no city list', async () => {
      three();
      await ready();
      expect(screen.queryByRole('button', { name: 'Previous city' })).toBeNull();
      expect(screen.queryByRole('button', { name: 'Next city' })).toBeNull();
      expect(screen.queryByRole('tablist', { name: 'Saved cities' })).toBeNull();
      expect(screen.queryByRole('tab', { name: /Seattle/ })).toBeNull();
      expect(screen.queryByRole('dialog', { name: 'Saved cities' })).toBeNull();
    });

    it('the footer "Cities" button is gone while cities exist', async () => {
      three();
      await ready();
      expect(screen.queryByRole('button', { name: 'Cities' })).toBeNull();
    });

    it('the hero city name is a button with a popup, collapsed, named after the city, inside weather-city', async () => {
      three();
      await ready();
      const button = cityButton();
      expect(button.tagName).toBe('BUTTON');
      expect(button.getAttribute('aria-haspopup')).toBe('dialog');
      expect(button.getAttribute('aria-expanded')).toBe('false');
      expect(button.getAttribute('aria-label') ?? flat(button.textContent)).toMatch(/^Seattle, Washington, United States\. Change city$/);
      expect(tid('weather-city').contains(button)).toBe(true);
      expect(text('weather-city')).toContain('2:20 PM');
    });

    it('keeps the default star beside the name when the shown city is the default', async () => {
      three({ activeCityId: TOKYO.id });
      await ready();
      expect(text('weather-city')).toContain('★');
      expect(text('weather-city')).toContain('Tokyo');
    });

    it('the empty state keeps its "Add a city" button', async () => {
      h.seed(stateWith([], { units: 'metric', lastTab: 'weather' }));
      await open();
      expect(await screen.findByRole('button', { name: 'Add a city' })).toBeTruthy();
      expect(screen.queryByRole('button', { name: /Change city/ })).toBeNull();
    });
  });

  describe('opening', () => {
    it('click opens a modal dialog labelled by a "Saved cities" heading with the count, a close button, a filter and the list', async () => {
      three();
      await ready();
      await openPicker();
      expect(picker().getAttribute('aria-modal')).toBe('true');
      const heading = within(picker()).getByRole('heading', { name: 'Saved cities' });
      expect(picker().getAttribute('aria-labelledby')).toBe(heading.id);
      expect(picker().textContent).toMatch(/Saved cities[\s\S]*\b3\b/);
      expect(within(picker()).getByRole('button', { name: 'Close saved cities' })).toBeTruthy();
      const search = filter();
      expect(search.type).toBe('search');
      expect(search.getAttribute('placeholder')).toBe('Filter cities');
      expect(search.getAttribute('aria-controls')).toBe(within(picker()).getByRole('list').id);
      expect(within(picker()).getByRole('list').id).not.toBe('');
      expect(within(picker()).getByRole('button', { name: /^Manage cities/ })).toBeTruthy();
      expect(rowButtons()).toHaveLength(3);
      expect(cityButton().getAttribute('aria-expanded')).toBe('true');
    });

    it('moves focus onto the current city row, which is the only aria-current one', async () => {
      three({ activeCityId: TOKYO.id });
      await ready();
      await openPicker();
      await waitFor(() => expect(document.activeElement).toBe(rowOf('Tokyo')));
      expect(rowButtons().filter((row) => row.getAttribute('aria-current') === 'true')).toEqual([rowOf('Tokyo')]);
    });

    it('asks for a forecast of every saved city when it opens, once each, and not again from cache', async () => {
      three();
      await ready();
      expect(forecasts()).toHaveLength(1);
      await openPicker();
      await waitFor(() => expect(forecasts()).toHaveLength(3));
      const asked = forecasts().map((call) => `${call.latitude},${call.longitude}`).sort();
      expect(asked).toEqual([SEATTLE, TOKYO, LONDON].map((c) => `${c.latitude},${c.longitude}`).sort());
      await fireEvent.click(within(picker()).getByRole('button', { name: 'Close saved cities' }));
      await waitFor(pickerGone);
      await openPicker();
      await settle(100);
      expect(forecasts(), 'second open reads the cache').toHaveLength(3);
    });

    it('rows show full label, default marker, temp, condition, high, low, local time and showing-now in their names', async () => {
      await readyThree();
      await waitFor(() => expect(rowNames()).toEqual([
        'Seattle, Washington, United States, 20°, Rain, high 22°, low 12°, local time 2:20 PM, showing now',
        'Tokyo, Tokyo, Japan, default city, 20°, Rain, high 22°, low 12°, local time 7:20 AM',
        'London, England, United Kingdom, 20°, Rain, high 22°, low 12°, local time 10:20 PM'
      ]));
    });

    it('imperial units show in the rows too', async () => {
      three({ units: 'imperial' });
      await ready();
      await openPicker();
      await waitFor(() => expect(rowNames()[1]).toMatch(/68°, Rain, high 72°, low 54°/));
    });

    it('a row whose forecast has not arrived shows a placeholder, never NaN, undefined or null', async () => {
      h.onForecast(({ latitude }) => (latitude === SEATTLE.latitude ? forecastFor() : new Promise(() => {})));
      three();
      await ready();
      await openPicker();
      await waitFor(() => expect(forecasts()).toHaveLength(3));
      const tokyo = rowOf('Tokyo');
      expect(tokyo.textContent).toMatch(/Loading|–/);
      for (const row of rowButtons()) expect(`${row.getAttribute('aria-label') ?? ''} ${row.textContent}`).not.toMatch(/NaN|undefined|\bnull\b/);
      expect(picker().textContent).not.toMatch(/NaN|undefined|\bnull\b/);
    });

    it('a row whose forecast failed says "Unavailable" and the others keep their numbers', async () => {
      h.onForecast(({ latitude }) => {
        if (latitude === TOKYO.latitude) throw weatherFailure('offline');
        return forecastFor();
      });
      three();
      await ready();
      await openPicker();
      await waitFor(() => expect(rowOf('Tokyo').textContent).toContain('Unavailable'));
      expect(rowOf('Tokyo').textContent).not.toMatch(/NaN|undefined|\bnull\b/);
      expect(rowOf('London').textContent).not.toContain('Unavailable');
      expect(rowOf('London').textContent).toContain('20°');
    });

    it('renders hostile city text as text, never as markup, in the picker rows', async () => {
      const evil = { ...TOKYO, name: '<img src=x onerror="window.__pwn=1">', admin1: '<b id="pwn">x</b>' };
      h.seed(stateWith([SEATTLE, evil], { units: 'metric', lastTab: 'weather' }));
      await ready();
      await openPicker();
      await waitFor(() => expect(forecasts()).toHaveLength(2));
      expect(document.getElementById('pwn')).toBeNull();
      expect(picker().querySelector('img[src="x"]')).toBeNull();
      expect((window as unknown as { __pwn?: number }).__pwn).toBeUndefined();
      expect(picker().textContent).toContain('<img src=x');
      await type('<img');
      expect(rowButtons()).toHaveLength(1);
    });
  });

  describe('filter', () => {
    it('is client side, case insensitive and matches the full city label, with no search request', async () => {
      await readyThree();
      await type('TOK');
      expect(rowNames().map((n) => n.split(',')[0])).toEqual(['Tokyo']);
      await type('japan');
      expect(rowNames().map((n) => n.split(',')[0])).toEqual(['Tokyo']);
      await type('washington');
      expect(rowNames().map((n) => n.split(',')[0])).toEqual(['Seattle']);
      await type('  ');
      expect(rowButtons()).toHaveLength(3);
      await type('UNITED');
      expect(rowNames().map((n) => n.split(',')[0])).toEqual(['Seattle', 'London']);
      expect(h.calls('weather_search_cities')).toHaveLength(0);
    });

    it('zero matches hides every row and announces a polite status naming the query', async () => {
      await readyThree();
      await type('zzz');
      expect(within(picker()).queryAllByRole('button', { name: /Seattle|Tokyo|London/ })).toHaveLength(0);
      const status = within(picker()).getByRole('status');
      expect(flat(status.textContent)).toBe('No saved city matches “zzz”');
      await type('lon');
      expect(rowButtons()).toHaveLength(1);
    });

    it('hostile filter text is shown as text in the status', async () => {
      await readyThree();
      await type('<b id="pwn2">x</b>');
      expect(flat(within(picker()).getByRole('status').textContent)).toBe('No saved city matches “<b id="pwn2">x</b>”');
      expect(document.getElementById('pwn2')).toBeNull();
    });

    it('ArrowDown in the filter focuses the first visible row', async () => {
      await readyThree();
      await type('lon');
      filter().focus();
      await key(filter(), 'ArrowDown');
      await waitFor(() => expect(document.activeElement).toBe(rowOf('London')));
    });

    it('Enter in the filter picks the first visible match: saves it active and closes', async () => {
      await readyThree();
      await type('tok');
      filter().focus();
      await key(filter(), 'Enter');
      await waitFor(() => expect(saves().at(-1)?.value.activeCityId).toBe(TOKYO.id));
      await waitFor(pickerGone);
      await waitFor(() => expect(text('weather-city')).toContain('Tokyo'));
    });

    it('Enter in the filter with no match does nothing', async () => {
      await readyThree();
      await type('zzz');
      filter().focus();
      await key(filter(), 'Enter');
      await settle(80);
      expect(saves()).toHaveLength(0);
      expect(picker()).toBeTruthy();
    });

    it('resets to empty with every row back each time the picker opens', async () => {
      await readyThree();
      await type('tok');
      await fireEvent.click(within(picker()).getByRole('button', { name: 'Close saved cities' }));
      await waitFor(pickerGone);
      await openPicker();
      expect(filter().value).toBe('');
      expect(rowButtons()).toHaveLength(3);
    });
  });

  describe('keyboard in the list', () => {
    it('ArrowDown / ArrowUp move among visible rows and clamp at the ends', async () => {
      await readyThree();
      await waitFor(() => expect(document.activeElement).toBe(rowOf('Seattle')));
      await key(rowOf('Seattle'), 'ArrowDown');
      await waitFor(() => expect(document.activeElement).toBe(rowOf('Tokyo')));
      await key(rowOf('Tokyo'), 'ArrowDown');
      await waitFor(() => expect(document.activeElement).toBe(rowOf('London')));
      await key(rowOf('London'), 'ArrowDown');
      await settle(40);
      expect(document.activeElement).toBe(rowOf('London'));
      await key(rowOf('London'), 'ArrowUp');
      await waitFor(() => expect(document.activeElement).toBe(rowOf('Tokyo')));
    });

    it('Home and End jump to the first and last row', async () => {
      await readyThree();
      await key(rowOf('Seattle'), 'End');
      await waitFor(() => expect(document.activeElement).toBe(rowOf('London')));
      await key(rowOf('London'), 'Home');
      await waitFor(() => expect(document.activeElement).toBe(rowOf('Seattle')));
    });

    it('ArrowUp on the first row moves to the filter', async () => {
      await readyThree();
      await key(rowOf('Seattle'), 'ArrowUp');
      await waitFor(() => expect(document.activeElement).toBe(filter()));
    });

    it('arrow navigation only visits rows that survive the filter', async () => {
      await readyThree();
      await type('united'); // Seattle and London match, Tokyo does not
      rowOf('Seattle').focus();
      await key(rowOf('Seattle'), 'ArrowDown');
      await waitFor(() => expect(document.activeElement).toBe(rowOf('London')));
      await key(rowOf('London'), 'ArrowUp');
      await waitFor(() => expect(document.activeElement).toBe(rowOf('Seattle')));
    });

    it('Tab is trapped: from the last control it wraps to the first and Shift+Tab from the first to the last', async () => {
      await readyThree();
      const focusable = () => Array.from(picker().querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])'))
        .filter((el) => el.tabIndex >= 0);
      const first = focusable()[0];
      const last = focusable().at(-1)!;
      last.focus();
      await key(last, 'Tab');
      await waitFor(() => expect(document.activeElement).toBe(first));
      await key(first, 'Tab', { shiftKey: true });
      await waitFor(() => expect(document.activeElement).toBe(last));
      expect(picker().contains(document.activeElement)).toBe(true);
    });
  });

  describe('picking', () => {
    it('clicking another city saves it as active, closes, shows it and returns focus to the city button', async () => {
      await readyThree();
      const revision = h.revision();
      await fireEvent.click(rowOf('London'));
      await waitFor(() => expect(saves()).toHaveLength(1));
      expect(saves()[0].expectedRevision).toBe(revision);
      expect(saves()[0].value.activeCityId).toBe(LONDON.id);
      expect(saves()[0].value.cities.map((c: { id: string }) => c.id)).toEqual([SEATTLE.id, TOKYO.id, LONDON.id]);
      await waitFor(pickerGone);
      await waitFor(() => expect(text('weather-city')).toContain('London'));
      await waitFor(() => expect(document.activeElement).toBe(cityButton()));
      expect(cityButton().getAttribute('aria-expanded')).toBe('false');
      expect(h.calls('save_ui_state')).toHaveLength(0);
    });

    it('picking the current city only closes: no save, focus back on the city button', async () => {
      await readyThree();
      await fireEvent.click(rowOf('Seattle'));
      await waitFor(pickerGone);
      await settle(80);
      expect(saves()).toHaveLength(0);
      await waitFor(() => expect(document.activeElement).toBe(cityButton()));
    });

    it('a revisit inside ten minutes uses the cache: picking back and forth requests no city twice', async () => {
      h.seed(stateWith([SEATTLE, TOKYO], { units: 'metric', lastTab: 'weather' }));
      await ready();
      await openPicker();
      await fireEvent.click(rowOf('Tokyo'));
      await waitFor(() => expect(text('weather-city')).toContain('Tokyo'));
      await openPicker();
      await fireEvent.click(rowOf('Seattle'));
      await waitFor(() => expect(text('weather-city')).toContain('Seattle'));
      await settle(80);
      expect(forecasts()).toHaveLength(2);
    });

    it('a slow answer for a city the user already left never overwrites the one on screen', async () => {
      let releaseSeattle: (value: unknown) => void = () => {};
      h.onForecast(({ latitude }) => (latitude === SEATTLE.latitude
        ? new Promise((resolve) => { releaseSeattle = resolve; })
        : forecastFor({ offsetSeconds: 32400, timezone: 'Asia/Tokyo', current: { tempC: 7 } })));
      h.seed(stateWith([SEATTLE, TOKYO], { units: 'metric', lastTab: 'weather' }));
      await open();
      await screen.findByTestId('weather-loading');
      await openPicker();
      await fireEvent.click(rowOf('Tokyo'));
      await waitFor(() => expect(text('weather-temp')).toBe('7°'));
      releaseSeattle(forecastFor({ current: { tempC: 31 } }));
      await settle(100);
      expect(text('weather-temp')).toBe('7°');
      expect(text('weather-city')).toContain('Tokyo');
    });
  });

  describe('closing', () => {
    it('the Close button closes and returns focus to the city button, saving nothing', async () => {
      await readyThree();
      await fireEvent.click(within(picker()).getByRole('button', { name: 'Close saved cities' }));
      await waitFor(pickerGone);
      await waitFor(() => expect(document.activeElement).toBe(cityButton()));
      expect(saves()).toHaveLength(0);
    });

    it('a click on the scrim closes and returns focus to the city button', async () => {
      await readyThree();
      await fireEvent.click(screen.getByTestId('weather-city-scrim'));
      await waitFor(pickerGone);
      await waitFor(() => expect(document.activeElement).toBe(cityButton()));
      expect(saves()).toHaveLength(0);
    });

    it('Escape on a row closes the picker, returns focus, and never hides the island panel', async () => {
      await readyThree();
      await key(rowOf('Seattle'), 'Escape');
      await waitFor(pickerGone);
      await waitFor(() => expect(document.activeElement).toBe(cityButton()));
      await settle(60);
      expect(hides()).toHaveLength(0);
      await key(screen.getByRole('dialog', { name: 'Media and weather' }), 'Escape');
      await waitFor(() => expect(hides()).toHaveLength(1));
    });

    it('Escape in the filter with text clears the text first and keeps the picker open', async () => {
      await readyThree();
      await type('tok');
      filter().focus();
      await key(filter(), 'Escape');
      await waitFor(() => expect(filter().value).toBe(''));
      expect(picker()).toBeTruthy();
      expect(rowButtons()).toHaveLength(3);
      expect(hides()).toHaveLength(0);
      await key(filter(), 'Escape');
      await waitFor(pickerGone);
      await waitFor(() => expect(document.activeElement).toBe(cityButton()));
      expect(hides()).toHaveLength(0);
    });

    it('closing the panel while the picker is open drops it', async () => {
      await readyThree();
      await h.events.emit('island-panel:closed');
      await waitFor(pickerGone);
    });
  });

  describe('Manage cities and bracket keys', () => {
    it('"Manage cities…" closes the picker and opens the manager; Done returns focus to the city button', async () => {
      await readyThree();
      await fireEvent.click(within(picker()).getByRole('button', { name: /^Manage cities/ }));
      await waitFor(pickerGone);
      const manager = await screen.findByRole('dialog', { name: 'Manage cities' });
      await fireEvent.click(within(manager).getByRole('button', { name: 'Done' }));
      await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Manage cities' })).toBeNull());
      await waitFor(() => expect(document.activeElement).toBe(cityButton()));
    });

    it('"]" and "[" step the city (clamped) while neither dialog is open', async () => {
      three({ defaultCityId: null, activeCityId: null });
      await ready();
      await fireEvent.keyDown(dialog(), { key: ']' });
      await waitFor(() => expect(text('weather-city')).toContain('Tokyo'));
      await fireEvent.keyDown(dialog(), { key: ']' });
      await waitFor(() => expect(text('weather-city')).toContain('London'));
      await fireEvent.keyDown(dialog(), { key: ']' });
      expect(text('weather-city')).toContain('London');
      await fireEvent.keyDown(dialog(), { key: '[' });
      await waitFor(() => expect(text('weather-city')).toContain('Tokyo'));
      await waitFor(() => expect(saves().at(-1)?.value.activeCityId).toBe(TOKYO.id));
    });

    it('"]" and "[" are no-ops while the picker is open and work again after it closes', async () => {
      await readyThree();
      await key(rowOf('Seattle'), ']');
      await key(rowOf('Seattle'), '[');
      await settle(80);
      expect(saves()).toHaveLength(0);
      expect(text('weather-city')).toContain('Seattle');
      await key(rowOf('Seattle'), 'Escape');
      await waitFor(pickerGone);
      await fireEvent.keyDown(dialog(), { key: ']' });
      await waitFor(() => expect(text('weather-city')).toContain('Tokyo'));
    });

    it('"]" is a no-op while the manager is open', async () => {
      await readyThree();
      await fireEvent.click(within(picker()).getByRole('button', { name: /^Manage cities/ }));
      await screen.findByRole('dialog', { name: 'Manage cities' });
      await fireEvent.keyDown(dialog(), { key: ']' });
      await settle(80);
      expect(saves()).toHaveLength(0);
    });
  });

  describe('state changes while the picker is open', () => {
    const withCities = (...cities: Array<typeof SEATTLE>) => stateWith(cities, { units: 'metric', lastTab: 'weather', activeCityId: SEATTLE.id });
    // jsdom has no inert reflection: Svelte sets the `inert` property, so read the property (or the attribute) up the ancestors.
    const headerInert = () => { for (let el: Element | null = screen.getByTestId('island-carousel-header'); el; el = el.parentElement) if ((el as HTMLElement & { inert?: boolean }).inert === true || el.hasAttribute('inert')) return true; return false; };

    it('cities dropping to zero close the picker and free the header; adding one later does not reopen it', async () => {
      await readyThree();
      expect(headerInert()).toBe(true);
      h.seed(stateWith([], { units: 'metric', lastTab: 'weather' }));
      await waitFor(pickerGone);
      await waitFor(() => expect(headerInert()).toBe(false));
      await screen.findByTestId('weather-empty');
      h.seed(withCities(SEATTLE));
      await screen.findByTestId('weather-temp');
      await settle(100);
      pickerGone();
      expect(headerInert()).toBe(false);
      expect(cityButton().getAttribute('aria-expanded')).toBe('false');
    });

    it('a city with non-finite daily low/high never puts NaN in any row style, and the other rows keep their bars', async () => {
      h.onForecast(({ latitude }) => {
        const value = forecastFor();
        if (latitude === TOKYO.latitude) { value.daily[0].minC = Number.NaN; value.daily[0].maxC = Number.NaN; }
        return value;
      });
      await readyThree();
      await settle(100);
      const styled = Array.from(picker().querySelectorAll('[style]')).map((el) => el.getAttribute('style') ?? '');
      expect(styled.join(' | ')).not.toMatch(/NaN|undefined|Infinity/);
      expect(picker().innerHTML).not.toMatch(/NaN|Infinity/);
      const bars = picker().querySelectorAll('.weather-picker-bar i');
      expect(bars.length).toBeGreaterThanOrEqual(2);
      for (const bar of Array.from(bars)) {
        expect((bar as HTMLElement).style.left).toMatch(/^[\d.]+%$/);
        expect((bar as HTMLElement).style.width).toMatch(/^[\d.]+%$/);
      }
    });

    it('a city added while the picker is open gets exactly one forecast request', async () => {
      await readyThree();
      h.seed(withCities(SEATTLE, TOKYO, LONDON, SPRINGFIELD_IL));
      await waitFor(() => expect(rowButtons()).toHaveLength(4));
      await waitFor(() => expect(forecasts().filter((call) => call.latitude === SPRINGFIELD_IL.latitude)).toHaveLength(1));
      await settle(120);
      expect(forecasts().filter((call) => call.latitude === SPRINGFIELD_IL.latitude)).toHaveLength(1);
      expect(forecasts()).toHaveLength(4);
      await waitFor(() => expect(rowOf('Springfield').textContent).toContain('20°'));
    });

    it('removing the focused row externally moves focus to the filter; Escape then closes and returns focus to the city button', async () => {
      await readyThree();
      rowOf('Tokyo').focus();
      expect(document.activeElement).toBe(rowOf('Tokyo'));
      h.seed(withCities(SEATTLE, LONDON));
      await waitFor(() => expect(rowButtons()).toHaveLength(2));
      await waitFor(() => expect(document.activeElement).toBe(filter()));
      expect(document.activeElement).not.toBe(document.body);
      await key(filter(), 'Escape');
      await waitFor(pickerGone);
      await waitFor(() => expect(document.activeElement).toBe(cityButton()));
      expect(hides()).toHaveLength(0);
    });
  });

  describe('Enter in the filter', () => {
    it.each(['', '   '])('with a blank filter (%j) does nothing: the picker stays and nothing is saved', async (blank) => {
      await readyThree();
      if (blank) await type(blank);
      filter().focus();
      await key(filter(), 'Enter');
      await settle(100);
      expect(picker()).toBeTruthy();
      expect(saves()).toHaveLength(0);
      expect(rowButtons()).toHaveLength(3);
    });

    it('with a query still picks the first match', async () => {
      await readyThree();
      await type('lon');
      filter().focus();
      await key(filter(), 'Enter');
      await waitFor(() => expect(saves().at(-1)?.value.activeCityId).toBe(LONDON.id));
      await waitFor(pickerGone);
    });
  });

  it('opens on the active city, else the default city, else the first', async () => {
    three({ activeCityId: null });
    await ready();
    expect(forecasts()[0]).toEqual({ latitude: TOKYO.latitude, longitude: TOKYO.longitude });
    expect(text('weather-city')).toContain('Tokyo');
    expect(text('weather-city')).toContain('★');
  });

  it('opens on the persisted active city over the default', async () => {
    three({ activeCityId: LONDON.id });
    await ready();
    expect(text('weather-city')).toContain('London');
    expect(text('weather-city')).not.toContain('★');
  });
});

describe('fetch lifecycle', () => {
  it('never fetches before the panel is opened or after it is closed', async () => {
    await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
    render(IslandPanelSurface);
    await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
    await settle(150);
    expect(forecasts()).toHaveLength(0);
    await h.events.emit('island-panel:open');
    await screen.findByTestId('weather-temp');
    expect(forecasts()).toHaveLength(1);
    await h.events.emit('island-panel:closed');
    h.seed(stateWith([SEATTLE, TOKYO], { units: 'metric', lastTab: 'weather', activeCityId: TOKYO.id }));
    await settle(200);
    expect(forecasts(), 'a state change while closed fetches nothing').toHaveLength(1);
  });

  it('reopening inside ten minutes keeps the cache; after ten minutes it refetches', async () => {
    await ready();
    await h.events.emit('island-panel:closed');
    pinDate(NOW_MS + 9 * 60_000);
    await h.events.emit('island-panel:open');
    await settle(100);
    expect(forecasts()).toHaveLength(1);
    await h.events.emit('island-panel:closed');
    pinDate(NOW_MS + 11 * 60_000);
    await h.events.emit('island-panel:open');
    await waitFor(() => expect(forecasts()).toHaveLength(2));
  });

  it('shows a skeleton while the first answer is pending', async () => {
    let release: (value: unknown) => void = () => {};
    h.onForecast(() => new Promise((resolve) => { release = resolve; }));
    await open();
    expect(await screen.findByTestId('weather-loading')).toBeTruthy();
    expect(screen.queryByTestId('weather-temp')).toBeNull();
    release(forecastFor());
    await screen.findByTestId('weather-temp');
    expect(screen.queryByTestId('weather-loading')).toBeNull();
  });
});

describe('failure states', () => {
  async function openThenGoStale(failure: unknown) {
    await ready();
    await h.events.emit('island-panel:closed');
    h.onForecast(() => { throw failure; });
    pinDate(NOW_MS + 11 * 60_000);
    await h.events.emit('island-panel:open');
  }

  it('offline with cached data keeps the data and adds an "Offline · showing data from" banner', async () => {
    await openThenGoStale(weatherFailure('offline'));
    const banner = await screen.findByTestId('weather-banner');
    expect(flat(banner.textContent)).toMatch(/^Offline · showing data from \d{1,2}:\d{2} (AM|PM)/);
    expect(text('weather-temp')).toBe('20°');
    expect(within(banner).getByRole('button', { name: 'Retry' })).toBeTruthy();
    expect(screen.queryByTestId('weather-error')).toBeNull();
  });

  it.each(['timeout', 'badResponse'] as const)('%s with cached data also keeps the data and says the numbers are old', async (kind) => {
    await openThenGoStale(weatherFailure(kind));
    const banner = await screen.findByTestId('weather-banner');
    expect(flat(banner.textContent)).toMatch(/showing data from/);
    expect(text('weather-temp')).toBe('20°');
  });

  it('Retry on the banner refetches and clears it on success', async () => {
    await openThenGoStale(weatherFailure('offline'));
    const banner = await screen.findByTestId('weather-banner');
    h.onForecast(() => forecastFor({ nowMs: NOW_MS + 11 * 60_000, current: { tempC: 22 } }));
    await fireEvent.click(within(banner).getByRole('button', { name: 'Retry' }));
    await waitFor(() => expect(text('weather-temp')).toBe('22°'));
    expect(screen.queryByTestId('weather-banner')).toBeNull();
  });

  it('with no data an error card appears (no invented numbers) and Retry recovers', async () => {
    h.onForecast(() => { throw weatherFailure('offline'); });
    await open();
    const card = await screen.findByTestId('weather-error');
    expect(screen.queryByTestId('weather-temp')).toBeNull();
    expect(card.textContent).not.toMatch(/NaN|undefined|\bnull\b|\d°/);
    h.onForecast(() => forecastFor());
    await fireEvent.click(within(card).getByRole('button', { name: 'Retry' }));
    await screen.findByTestId('weather-temp');
    expect(screen.queryByTestId('weather-error')).toBeNull();
    expect(forecasts()).toHaveLength(2);
  });

  it('a malformed forecast is an error, not a crash: the tab bar and Media still work', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    h.onForecast(() => ({ current: 'rain', hourly: 3 }));
    await open();
    await settle(150);
    expect(dialog().textContent).not.toMatch(/NaN|undefined/);
    await fireEvent.click(within(screen.getByRole('tablist', { name: 'Panel' })).getByRole('tab', { name: /^Media/ }));
    await screen.findByText('Song');
  });
});

describe('no cities', () => {
  beforeEach(() => {
    h.seed(stateWith([], { units: 'metric', lastTab: 'weather' }));
  });

  it('shows the empty state with an "Add a city" button, no forecast request and no tiles', async () => {
    await open();
    const empty = await screen.findByTestId('weather-empty');
    expect(within(empty).getByRole('button', { name: 'Add a city' })).toBeTruthy();
    await settle(100);
    expect(forecasts()).toHaveLength(0);
    expect(screen.queryByTestId('weather-temp')).toBeNull();
    expect(screen.queryByTestId('weather-tile-wind')).toBeNull();
    expect(screen.queryByRole('tablist', { name: 'Saved cities' })).toBeNull();
  });

  it('"Add a city" opens the manager with the search field focused', async () => {
    await open();
    await fireEvent.click(await screen.findByRole('button', { name: 'Add a city' }));
    const manager = await screen.findByRole('dialog', { name: 'Manage cities' });
    const search = within(manager).getByRole('searchbox', { name: 'Search cities' });
    await waitFor(() => expect(document.activeElement).toBe(search));
  });

  it('with the section absent entirely the panel behaves as the default state (Media first)', async () => {
    h.seed(null);
    await open(); // revision 2 with a null value: absent
    await screen.findByText('Song');
    expect(within(screen.getByRole('tablist', { name: 'Panel' })).getByRole('tab', { name: /^Media/ }).getAttribute('aria-selected')).toBe('true');
    expect(forecasts()).toHaveLength(0);
  });
});

// ------------------------------------------------------------------------------------------------ resizable layout
// The surface measures its root (ResizeObserver, content box) and passes `size` to the tab; panelLayout(contentW, contentH)
// (src/features/island/panelLayout.ts) decides the tier (data-panel-tier on the dialog), the number of day rows and tiles, the
// graph box and the hour strip. Accessible names: list "<n>-day forecast", list "Next <8|16> hours" (wide only). Extra test ids:
// weather-tile-aqi and weather-tile-feels (the 6-tile tiers), weather-summary ("Next 24 h: ...", wide only).
describe('responsive layout', () => {
  let ro: PanelObserver;
  beforeEach(() => { ro = installPanelObserver(); });
  const sizeTo = async (contentWidth: number, contentHeight: number) => {
    expect(ro.observed(), 'the panel root (#island-panel) must be observed with a ResizeObserver').toBeGreaterThan(0);
    ro.fire(contentWidth, contentHeight);
  };
  const days = () => screen.getAllByTestId('weather-day');
  const tileIds = () => ['wind', 'uv', 'sun', 'humidity', 'aqi', 'feels'].filter((id) => screen.queryByTestId(`weather-tile-${id}`));
  const tier = () => dialog().getAttribute('data-panel-tier');

  it('compact (378x598): 5 day rows with the peak chance, 4 tiles, no hour strip, graph box 346x104', async () => {
    await ready();
    await sizeTo(378, 598);
    await waitFor(() => expect(tier()).toBe('compact'));
    expect(screen.getByRole('list', { name: '5-day forecast' })).toBeTruthy();
    expect(days()).toHaveLength(5);
    expect(tileIds()).toEqual(['wind', 'uv', 'sun', 'humidity']);
    expect(screen.queryByRole('list', { name: /^Next \d+ hours$/ })).toBeNull();
    expect(screen.getByRole('group', { name: /^Temperature, next 24 hours/ }).querySelector('svg')!.getAttribute('viewBox')).toBe('0 0 346 104');
  });

  it('shows the daily peak chance only where it is at least 20% (and never "null" or "NaN")', async () => {
    await ready();
    await sizeTo(558, 698);
    await waitFor(() => expect(days()).toHaveLength(7));
    const rows = days().map((row) => flat(row.textContent));
    expect(rows[0]).toContain('90%');
    expect(rows[1]).toContain('40%');
    expect(rows[2]).not.toMatch(/%/);
    expect(rows[3]).not.toMatch(/%/);
    expect(rows[4]).toContain('80%');
    expect(rows[5]).toContain('100%');
    expect(rows[6], 'the last day has no chance (null)').not.toMatch(/%|null|NaN|undefined/);
    expect(days().filter((row) => row.querySelector('[data-now-dot]'))).toEqual([days()[0]]);
  });

  it('medium (558x698): 7 days, 6 tiles in one row, no hour strip, graph 526x144', async () => {
    await ready();
    await sizeTo(558, 698);
    await waitFor(() => expect(tier()).toBe('medium'));
    expect(screen.getByRole('list', { name: '7-day forecast' })).toBeTruthy();
    expect(days()).toHaveLength(7);
    expect(tileIds()).toEqual(['wind', 'uv', 'sun', 'humidity', 'aqi', 'feels']);
    expect(screen.queryByRole('list', { name: /^Next \d+ hours$/ })).toBeNull();
    expect(screen.getByRole('group', { name: /^Temperature, next 24 hours/ }).querySelector('svg')!.getAttribute('viewBox')).toBe('0 0 526 144');
  });

  it('wide (758x898): 7 days, 6 tiles, the 24 h summary and a two-row hour strip, graph 373x281 (0.85 of the layout 330, the rest goes to the radar)', async () => {
    await ready();
    await sizeTo(758, 898);
    await waitFor(() => expect(tier()).toBe('wide'));
    expect(days()).toHaveLength(7);
    expect(tileIds()).toEqual(['wind', 'uv', 'sun', 'humidity', 'aqi', 'feels']);
    expect(text('weather-summary')).toBe('Next 24 h: from 20° now, high 21°, low 10°.');
    const strip = screen.getByRole('list', { name: 'Next 16 hours' });
    expect(within(strip).getAllByRole('listitem')).toHaveLength(16);
    expect(screen.getByRole('group', { name: /^Temperature, next 24 hours/ }).querySelector('svg')!.getAttribute('viewBox')).toBe('0 0 373 281');
  });

  it('the tier flips exactly at 517/518 and 677/678 content px', async () => {
    await ready();
    for (const [width, expected] of [[517, 'compact'], [518, 'medium'], [677, 'medium'], [678, 'wide'], [517, 'compact']] as const) {
      await sizeTo(width, 598);
      await waitFor(() => expect(tier(), `${width}`).toBe(expected));
    }
  });

  it('day rows follow the height: 5 at 598, 6 at 646, 7 at 694 (boundaries 645/646, 693/694)', async () => {
    await ready();
    for (const [height, rows] of [[598, 5], [645, 5], [646, 6], [693, 6], [694, 7], [898, 7]] as const) {
      await sizeTo(378, height);
      await waitFor(() => expect(days(), `${height}`).toHaveLength(rows));
    }
  });

  it('the wide hour strip is one row of 8 at normal height and two rows of 16 from 798', async () => {
    await ready();
    await sizeTo(700, 700);
    const one = await screen.findByRole('list', { name: 'Next 8 hours' });
    expect(within(one).getAllByRole('listitem')).toHaveLength(8);
    await sizeTo(700, 797);
    await screen.findByRole('list', { name: 'Next 8 hours' });
    await sizeTo(700, 798);
    expect(within(await screen.findByRole('list', { name: 'Next 16 hours' })).getAllByRole('listitem')).toHaveLength(16);
  });

  it('hour strip items: time, condition glyph, temperature and a chance only from 20%', async () => {
    await ready();
    await sizeTo(700, 700);
    const items = within(await screen.findByRole('list', { name: 'Next 8 hours' })).getAllByRole('listitem').map((item) => flat(item.textContent));
    // The strip starts at the NEXT hour (15:00 local, fixture hour 1): 21°, 70% chance; hour 4 (18:00): 19°, 10% = no chance shown.
    expect(items[0]).toContain('3PM');
    expect(items[0]).toContain('21°');
    expect(items[0]).toContain('70%');
    expect(items[1]).toContain('4PM');
    expect(items[3]).toContain('6PM');
    expect(items[3]).toContain('19°');
    expect(items[3]).not.toContain('%');
    expect(items.join(' ')).not.toMatch(/NaN|undefined|null/);
    const glyphs = within(screen.getByRole('list', { name: 'Next 8 hours' })).getAllByRole('img');
    expect(glyphs.length).toBeGreaterThanOrEqual(8);
    expect(glyphs[0].getAttribute('aria-label') ?? '').toMatch(/rain/i);
  });

  it('the air quality tile shows the value, a category and a colour dot; Feels like explains the difference', async () => {
    await ready();
    await sizeTo(558, 698);
    const aqi = await screen.findByTestId('weather-tile-aqi');
    expect(flat(aqi.textContent)).toContain('Air quality');
    expect(flat(aqi.textContent)).toContain('41');
    expect(flat(aqi.textContent)).toContain('Good');
    expect(aqi.querySelector('[data-aqi-level]')).not.toBeNull();
    const feels = flat(tid('weather-tile-feels').textContent);
    expect(feels).toContain('Feels like');
    expect(feels).toContain('18°');
    expect(feels).toContain('Wind chill');
  });

  it.each([
    [{ feelsC: 20 }, 'Same as air'],
    [{ feelsC: 23 }, 'Warmer']
  ])('Feels like with %o reads "%s"', async (current, label) => {
    h.onForecast(() => forecastFor({ current }));
    await ready();
    await sizeTo(558, 698);
    expect(flat((await screen.findByTestId('weather-tile-feels')).textContent)).toContain(label);
  });

  it('without air quality the AQI tile shows a dash (never NaN) and the Air quality graph metric disappears', async () => {
    h.onForecast(() => forecastFor({ aqi: null }));
    await ready();
    await sizeTo(558, 698);
    const aqi = await screen.findByTestId('weather-tile-aqi');
    expect(flat(aqi.textContent)).toMatch(/[–-]/);
    expect(aqi.textContent).not.toMatch(/NaN|undefined|null/);
    expect(screen.queryByRole('tab', { name: 'Air quality' })).toBeNull();
    expect(within(screen.getByRole('tablist', { name: 'Graph metric' })).getAllByRole('tab')).toHaveLength(7);
  });

  it('imperial units re-format the graph, the strip and the day rows without refetching', async () => {
    h.seed(stateWith([SEATTLE], { units: 'imperial', lastTab: 'weather' }));
    await ready();
    await sizeTo(758, 898);
    expect(text('weather-summary')).toBe('Next 24 h: from 68° now, high 70°, low 50°.');
    expect(within(screen.getByRole('list', { name: 'Next 16 hours' })).getAllByRole('listitem')[0].textContent).toContain('70°');
    expect(forecasts()).toHaveLength(1);
  });

  it('radar is a card (wide / xwide) or the last metric tab (compact / medium), never a pill or tile', async () => {
    await ready();
    for (const [width, height] of [[378, 598], [558, 698], [758, 898]] as const) {
      await sizeTo(width, height);
      await settle(20);
      expect(screen.queryByRole('button', { name: /^radar$/i }), 'no radar pill').toBeNull();
      expect(dialog().querySelector('[data-testid^="weather-tile-radar"]'), 'no radar tile').toBeNull();
      const tabs = [...dialog().querySelectorAll('[role="tablist"][aria-label="Graph metric"] [role="tab"]')];
      const radarTabs = tabs.filter((tab) => /radar/i.test(tab.getAttribute('aria-label') ?? tab.textContent ?? ''));
      if (width < 678) expect(radarTabs.at(-1) ?? null, `the Radar tab is the last metric tab at ${width}`).toBe(tabs.at(-1) ?? null);
      expect(radarTabs.length).toBeLessThanOrEqual(1);
    }
  });

  it('the sizes stay NaN-free through a stress sweep of the whole range', async () => {
    await ready();
    for (const [width, height] of [[378, 598], [430, 640], [517, 700], [518, 700], [600, 800], [677, 898], [678, 598], [758, 898]] as const) {
      await sizeTo(width, height);
      await settle(10);
      expect(dialog().textContent).not.toMatch(/NaN|undefined|Infinity/);
    }
  });
});
