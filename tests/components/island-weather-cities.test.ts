import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { setUiStateClientForTests, uiState } from '../../src/lib/uiState';
import { createWeatherHarness, pinDate, stateWith, type WeatherHarness } from '../support/weatherPanelHarness';
import { LONDON, NOW_MS, SEATTLE, SPRINGFIELD_IL, SPRINGFIELD_MO, SPRINGFIELD_OR, TOKYO, numberedCity } from '../support/weatherFixtures';
import IslandPanelSurface from '../../src/components/IslandPanelSurface.svelte';
import { useDefaultWindow } from '../support/panelSize';

// City manager sheet of the Weather tab. While cities exist it is reached through the city picker: the hero city button ("<city>.
// Change city") opens the "Saved cities" slide-over whose "Manage cities…" button closes it and opens `role="dialog"
// aria-modal="true" aria-label="Manage cities"`; the empty state's "Add a city" opens it directly. The footer "Cities" button is gone
// while cities exist.
//  * Search: `role="searchbox"` named "Search cities", typed text only (NO location / geolocation control, no geolocation
//    API use), debounced 300 ms, at least 2 trimmed characters, `weather_search_cities { query }`. Each result is a button named
//    "Add <City, Region, Country>"; clicking it or pressing Enter in the search field (first result) adds the city.
//  * Saved cities: one `data-testid="weather-saved-row"` per city with buttons "Set <name> as default" (aria-pressed),
//    "Move <name> up", "Move <name> down" (disabled at the ends) and "Remove <name>". Remove turns the row into
//    "Removed <name>" with an "Undo" button for 6 s. Duplicates (same provider id) are refused with a message containing
//    "already"; the 11th city is refused with a message that names the limit (10). A "Done" button closes the sheet.
//  * Focus is trapped while open; Escape closes the sheet (then the panel on the next Escape) and refocuses the hero city button.
// Every change is one `save_weather_state { value, expectedRevision }` (never `save_ui_state`).
let h: WeatherHarness;

beforeEach(() => {
  useDefaultWindow(); // jsdom reports 1024x768: pin the default 380x600 flyout as the fallback panel size
  pinDate(NOW_MS);
  h = createWeatherHarness({ weather: stateWith([SEATTLE, TOKYO], { units: 'metric', lastTab: 'weather' }) });
});
afterEach(() => {
  h.stop();
  vi.restoreAllMocks();
  resetStateFeedsForTests();
  setUiStateClientForTests(null);
});

const settle = (ms = 40) => new Promise((resolve) => setTimeout(resolve, ms));
const searches = () => h.calls('weather_search_cities');
const saves = () => h.calls('save_weather_state');
const lastSaved = () => saves().at(-1)!.value as ReturnType<typeof stateWith>;
const manager = () => screen.getByRole('dialog', { name: 'Manage cities' });
const searchBox = () => within(manager()).getByRole('searchbox', { name: 'Search cities' }) as HTMLInputElement;
const rows = () => within(manager()).getAllByTestId('weather-saved-row');
const rowNames = () => rows().map((row) => (row.textContent ?? '').replace(/\s+/g, ' ').trim());
const notice = () => ((within(manager()).queryByRole('alert') ?? within(manager()).queryByRole('status'))?.textContent ?? '');
const type = async (value: string) => { await fireEvent.input(searchBox(), { target: { value } }); };

async function open(seed?: ReturnType<typeof stateWith>) {
  if (seed) h.seed(seed);
  await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
  const view = render(IslandPanelSurface);
  await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
  await h.events.emit('island-panel:open');
  return view;
}
async function openManager(seed?: ReturnType<typeof stateWith>) {
  await open(seed);
  const entry = await waitFor(() => screen.queryByRole('button', { name: 'Add a city' }) ?? screen.getByRole('button', { name: /Change city/ }));
  await fireEvent.click(entry);
  if (entry.textContent?.trim() !== 'Add a city') await fireEvent.click(await screen.findByRole('button', { name: /^Manage cities/ }));
  await screen.findByRole('dialog', { name: 'Manage cities' });
}

describe('opening and semantics', () => {
  it('"Manage cities…" in the city picker opens a modal dialog named "Manage cities" with the search focused and the saved list', async () => {
    await openManager();
    expect(manager().getAttribute('aria-modal')).toBe('true');
    await waitFor(() => expect(document.activeElement).toBe(searchBox()));
    expect(rowNames().join('|')).toContain('Seattle');
    expect(rowNames().join('|')).toContain('Tokyo');
    expect(rows()).toHaveLength(2);
    expect(within(manager()).getByRole('button', { name: 'Done' })).toBeTruthy();
  });

  it('has no location, GPS or geolocation control and never touches navigator.geolocation', async () => {
    let touched = 0;
    Object.defineProperty(navigator, 'geolocation', { configurable: true, get: () => { touched += 1; return undefined; } });
    try {
      await openManager();
      await type('spring');
      await waitFor(() => expect(searches()).toHaveLength(1));
      const everyControl = [...screen.getAllByRole('button'), ...document.querySelectorAll('input')].map((el) =>
        `${el.getAttribute('aria-label') ?? ''} ${el.getAttribute('title') ?? ''} ${el.getAttribute('placeholder') ?? ''} ${el.textContent ?? ''}`);
      expect(everyControl.join('\n')).not.toMatch(/locat(e|ion)|gps|near me|nearby|current position|detect|geolocat|my city/i);
      expect(touched).toBe(0);
      const commands = h.ipc.calls.map((call) => call.command);
      expect(commands.filter((command) => /geo|locat|ip_|position/i.test(command) && command !== 'weather_search_cities')).toEqual([]);
    } finally {
      delete (navigator as unknown as { geolocation?: unknown }).geolocation;
    }
  });
});

describe('search', () => {
  it('waits 300 ms, searches once with the trimmed query, and shows every result with its region and country', async () => {
    await openManager();
    await type('  spring  ');
    await settle(150);
    expect(searches()).toHaveLength(0);
    await waitFor(() => expect(searches()).toHaveLength(1));
    expect(searches()).toEqual([{ query: 'spring' }]);
    for (const city of [SPRINGFIELD_IL, SPRINGFIELD_MO, SPRINGFIELD_OR]) {
      expect(await within(manager()).findByRole('button', { name: `Add ${city.name}, ${city.admin1}, ${city.country}` })).toBeTruthy();
    }
  });

  it('typing quickly collapses into one request for the final text', async () => {
    await openManager();
    for (const value of ['s', 'se', 'sea', 'seat']) {
      await type(value);
      await settle(40);
    }
    await waitFor(() => expect(searches()).toHaveLength(1));
    expect(searches()).toEqual([{ query: 'seat' }]);
  });

  it.each(['', ' ', 's', ' s ', '   '])('%j is below the two character minimum: no request and no results', async (value) => {
    await openManager();
    await type(value);
    await settle(420);
    expect(searches()).toHaveLength(0);
    expect(within(manager()).queryAllByRole('button', { name: /^Add / })).toHaveLength(0);
  });

  it('clearing the field drops the results and cancels a pending search', async () => {
    await openManager();
    await type('spring');
    await waitFor(() => expect(within(manager()).queryAllByRole('button', { name: /^Add / }).length).toBeGreaterThan(0));
    await type('');
    await waitFor(() => expect(within(manager()).queryAllByRole('button', { name: /^Add / })).toHaveLength(0));
    await type('lon');
    await type('');
    await settle(420);
    expect(searches().filter((call) => call.query === 'lon')).toHaveLength(0);
  });

  it('only the answer to the newest query is shown, even when an older one lands later', async () => {
    let releaseOld: (value: unknown) => void = () => {};
    h.onSearch(({ query }) => (query === 'spr'
      ? new Promise((resolve) => { releaseOld = resolve; })
      : [TOKYO]));
    await openManager();
    await type('spr');
    await waitFor(() => expect(searches()).toHaveLength(1));
    await type('tok');
    await within(manager()).findByRole('button', { name: /^Add Tokyo/ });
    releaseOld([SPRINGFIELD_IL]);
    await settle(80);
    expect(within(manager()).queryByRole('button', { name: /Springfield/ })).toBeNull();
    expect(within(manager()).getByRole('button', { name: /^Add Tokyo/ })).toBeTruthy();
  });

  it('a failing search is survived: the field stays usable and a later search works', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    h.onSearch(() => { throw { code: 'unavailable', message: 'offline', details: { kind: 'offline' } }; });
    await openManager();
    await type('lon');
    await waitFor(() => expect(searches()).toHaveLength(1));
    expect(searchBox().disabled).toBe(false);
    h.onSearch(() => [LONDON]);
    await type('lond');
    expect(await within(manager()).findByRole('button', { name: /^Add London/ })).toBeTruthy();
  });

  it('result text is rendered as text, never markup', async () => {
    h.onSearch(() => [{ ...TOKYO, id: 'om:1', name: '<img src=x onerror="window.__pwn=1">', admin1: '<b id="pwn">b</b>' }]);
    await openManager();
    await type('evil');
    await within(manager()).findByRole('button', { name: /^Add </ });
    expect(document.getElementById('pwn')).toBeNull();
    expect(manager().querySelector('img')).toBeNull();
  });
});

describe('adding', () => {
  it('clicking a result appends the city and saves exactly one new section value', async () => {
    await openManager();
    await type('spring');
    await fireEvent.click(await within(manager()).findByRole('button', { name: 'Add Springfield, Missouri, United States' }));
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(lastSaved().cities.map((city) => city.id)).toEqual([SEATTLE.id, TOKYO.id, SPRINGFIELD_MO.id]);
    expect(lastSaved().cities[2]).toEqual(SPRINGFIELD_MO);
    expect(saves()[0].expectedRevision).toBe(1);
    expect(h.calls('save_ui_state')).toHaveLength(0);
    await waitFor(() => expect(rows()).toHaveLength(3));
    expect(h.stored()?.cities).toHaveLength(3);
  });

  it('Enter in the search field adds the first result; with no results it does nothing', async () => {
    await openManager();
    await fireEvent.keyDown(searchBox(), { key: 'Enter' });
    await type('spring');
    await within(manager()).findByRole('button', { name: /^Add Springfield, Illinois/ });
    await fireEvent.keyDown(searchBox(), { key: 'Enter' });
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(lastSaved().cities.at(-1)?.id).toBe(SPRINGFIELD_IL.id);
    await type('zzzz');
    await waitFor(() => expect(within(manager()).queryAllByRole('button', { name: /^Add / })).toHaveLength(0));
    await fireEvent.keyDown(searchBox(), { key: 'Enter' });
    await settle(80);
    expect(saves()).toHaveLength(1);
  });

  it('refuses a city that is already saved (same provider id) with a message and no save', async () => {
    await openManager();
    await type('sea');
    await fireEvent.click(await within(manager()).findByRole('button', { name: /^Add Seattle/ }));
    await settle(100);
    expect(saves()).toHaveLength(0);
    expect(notice()).toMatch(/already/i);
    expect(rows()).toHaveLength(2);
  });

  it('refuses the 11th city with a message naming the limit, and no save', async () => {
    const ten = Array.from({ length: 10 }, (_, index) => numberedCity(index + 1));
    await openManager(stateWith(ten, { units: 'metric', lastTab: 'weather' }));
    expect(rows()).toHaveLength(10);
    await type('tok');
    await fireEvent.click(await within(manager()).findByRole('button', { name: /^Add Tokyo/ }));
    await settle(100);
    expect(saves()).toHaveLength(0);
    expect(notice()).toMatch(/10|ten|limit|maximum/i);
    expect(rows()).toHaveLength(10);
  });

  it('the ninth to tenth city is accepted', async () => {
    const nine = Array.from({ length: 9 }, (_, index) => numberedCity(index + 1));
    await openManager(stateWith(nine, { units: 'metric', lastTab: 'weather' }));
    await type('tok');
    await fireEvent.click(await within(manager()).findByRole('button', { name: /^Add Tokyo/ }));
    await waitFor(() => expect(saves()).toHaveLength(1));
    expect(lastSaved().cities).toHaveLength(10);
  });

  it('the first city added to an empty list becomes the shown city after Done', async () => {
    await openManager(stateWith([], { units: 'metric', lastTab: 'weather' }));
    await type('lon');
    await fireEvent.click(await within(manager()).findByRole('button', { name: /^Add London/ }));
    await waitFor(() => expect(saves()).toHaveLength(1));
    await fireEvent.click(within(manager()).getByRole('button', { name: 'Done' }));
    await waitFor(() => expect(h.calls('weather_forecast')).toEqual([{ latitude: LONDON.latitude, longitude: LONDON.longitude }]));
    await screen.findByTestId('weather-temp');
    expect(screen.queryByTestId('weather-empty')).toBeNull();
  });
});

describe('saved list', () => {
  it('the default star is a pressed-state toggle that saves defaultCityId and moves between cities', async () => {
    await openManager();
    const star = (name: string) => within(manager()).getByRole('button', { name: `Set ${name} as default` });
    expect(star('Seattle').getAttribute('aria-pressed')).toBe('false');
    expect(star('Tokyo').getAttribute('aria-pressed')).toBe('false');
    await fireEvent.click(star('Tokyo'));
    await waitFor(() => expect(lastSaved().defaultCityId).toBe(TOKYO.id));
    await waitFor(() => expect(star('Tokyo').getAttribute('aria-pressed')).toBe('true'));
    expect(star('Seattle').getAttribute('aria-pressed')).toBe('false');
    await fireEvent.click(star('Seattle'));
    await waitFor(() => expect(lastSaved().defaultCityId).toBe(SEATTLE.id));
    await waitFor(() => expect(star('Tokyo').getAttribute('aria-pressed')).toBe('false'));
  });

  it('move up / move down reorder and persist; the ends are disabled', async () => {
    await openManager(stateWith([SEATTLE, TOKYO, LONDON], { units: 'metric', lastTab: 'weather' }));
    const button = (name: string) => within(manager()).getByRole('button', { name }) as HTMLButtonElement;
    expect(button('Move Seattle up').disabled).toBe(true);
    expect(button('Move London down').disabled).toBe(true);
    expect(button('Move Seattle down').disabled).toBe(false);
    await fireEvent.click(button('Move London up'));
    await waitFor(() => expect(lastSaved().cities.map((city) => city.id)).toEqual([SEATTLE.id, LONDON.id, TOKYO.id]));
    await waitFor(() => expect(rowNames()[1]).toContain('London'));
    await fireEvent.click(button('Move Seattle down'));
    await waitFor(() => expect(lastSaved().cities.map((city) => city.id)).toEqual([LONDON.id, SEATTLE.id, TOKYO.id]));
    await waitFor(() => expect((button('Move London up')).disabled).toBe(true));
  });

  it('remove shows "Removed <name>" with Undo, and Undo restores the city at its old position', async () => {
    await openManager(stateWith([SEATTLE, TOKYO, LONDON], { units: 'metric', lastTab: 'weather', defaultCityId: TOKYO.id }));
    await fireEvent.click(within(manager()).getByRole('button', { name: 'Remove Tokyo' }));
    await waitFor(() => expect(lastSaved().cities.map((city) => city.id)).toEqual([SEATTLE.id, LONDON.id]));
    expect(lastSaved().defaultCityId === null || lastSaved().cities.some((city) => city.id === lastSaved().defaultCityId)).toBe(true);
    expect(lastSaved().activeCityId === null || lastSaved().cities.some((city) => city.id === lastSaved().activeCityId)).toBe(true);
    expect(await within(manager()).findByText(/Removed Tokyo/)).toBeTruthy();
    await fireEvent.click(within(manager()).getByRole('button', { name: 'Undo' }));
    await waitFor(() => expect(lastSaved().cities.map((city) => city.id)).toEqual([SEATTLE.id, TOKYO.id, LONDON.id]));
    await waitFor(() => expect(within(manager()).queryByRole('button', { name: 'Undo' })).toBeNull());
    expect(rows()).toHaveLength(3);
  });

  it('the Undo offer disappears after about six seconds', async () => {
    await openManager();
    await fireEvent.click(within(manager()).getByRole('button', { name: 'Remove Tokyo' }));
    await within(manager()).findByRole('button', { name: 'Undo' });
    await settle(5000);
    expect(within(manager()).queryByRole('button', { name: 'Undo' }), 'still offered at 5 s').toBeTruthy();
    await settle(1800);
    expect(within(manager()).queryByRole('button', { name: 'Undo' }), 'gone after 6 s').toBeNull();
    expect(lastSaved().cities.map((city) => city.id)).toEqual([SEATTLE.id]);
  }, 12000);

  it('removing the last city leaves the empty state with "Add a city"', async () => {
    await openManager(stateWith([SEATTLE], { units: 'metric', lastTab: 'weather', defaultCityId: SEATTLE.id, activeCityId: SEATTLE.id }));
    await fireEvent.click(within(manager()).getByRole('button', { name: 'Remove Seattle' }));
    await waitFor(() => expect(lastSaved().cities).toEqual([]));
    expect(lastSaved().defaultCityId).toBeNull();
    expect(lastSaved().activeCityId).toBeNull();
    await fireEvent.click(within(manager()).getByRole('button', { name: 'Done' }));
    expect(await screen.findByTestId('weather-empty')).toBeTruthy();
  });

  it('a stale save (another window changed the section) is caught, logged, and the list shows what Rust holds', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    await openManager();
    h.failSave(Object.assign(new Error('Saved weather changed in another window; reload and retry'), { code: 'stale' }));
    await fireEvent.click(within(manager()).getByRole('button', { name: 'Remove Tokyo' }));
    await waitFor(() => expect(error).toHaveBeenCalled());
    await waitFor(() => expect(rows()).toHaveLength(2));
    expect(h.stored()?.cities.map((city) => city.id)).toEqual([SEATTLE.id, TOKYO.id]);
  });
});

describe('closing and focus', () => {
  it('Done closes the sheet and returns focus to the hero city button', async () => {
    await openManager();
    await fireEvent.click(within(manager()).getByRole('button', { name: 'Done' }));
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Manage cities' })).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('button', { name: /Change city/ })));
  });

  it('Escape closes the sheet first and never hides the panel; the next Escape hides it', async () => {
    await openManager();
    await fireEvent.keyDown(searchBox(), { key: 'Escape' });
    // A first Escape may only clear a non-empty search; with an empty one it closes the sheet.
    if (screen.queryByRole('dialog', { name: 'Manage cities' })) await fireEvent.keyDown(searchBox(), { key: 'Escape' });
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Manage cities' })).toBeNull());
    expect(h.ipc.callsOf('hide_island_panel' as never)).toHaveLength(0);
    await waitFor(() => expect(document.activeElement).toBe(screen.getByRole('button', { name: /Change city/ })));
    await fireEvent.keyDown(screen.getByRole('dialog', { name: 'Media and weather' }), { key: 'Escape' });
    await waitFor(() => expect(h.ipc.callsOf('hide_island_panel' as never)).toHaveLength(1));
  });

  it('Escape with text in the search field handles the search first and the panel stays', async () => {
    await openManager();
    await type('spring');
    await within(manager()).findByRole('button', { name: /^Add Springfield, Illinois/ });
    await fireEvent.keyDown(searchBox(), { key: 'Escape' });
    await settle(60);
    expect(h.ipc.callsOf('hide_island_panel' as never)).toHaveLength(0);
    if (screen.queryByRole('dialog', { name: 'Manage cities' })) {
      expect(searchBox().value).toBe('');
      await fireEvent.keyDown(searchBox(), { key: 'Escape' });
    }
    await waitFor(() => expect(screen.queryByRole('dialog', { name: 'Manage cities' })).toBeNull());
    expect(h.ipc.callsOf('hide_island_panel' as never)).toHaveLength(0);
  });

  it('traps Tab: from the last control it wraps to the first, and Shift+Tab from the first wraps to the last', async () => {
    await openManager();
    const focusable = () => Array.from(manager().querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])'))
      .filter((el) => el.tabIndex >= 0);
    const first = focusable()[0];
    const last = focusable().at(-1)!;
    last.focus();
    await fireEvent.keyDown(last, { key: 'Tab' });
    await waitFor(() => expect(document.activeElement).toBe(first));
    await fireEvent.keyDown(first, { key: 'Tab', shiftKey: true });
    await waitFor(() => expect(document.activeElement).toBe(last));
    expect(manager().contains(document.activeElement)).toBe(true);
  });

  it('digit and bracket keys typed into the search field never switch tab or city', async () => {
    await openManager();
    searchBox().focus();
    for (const key of ['1', '2', '[', ']']) await fireEvent.keyDown(searchBox(), { key });
    await settle(80);
    expect(within(screen.getByRole('tablist', { name: 'Panel' })).getByRole('tab', { name: /^Weather/ }).getAttribute('aria-selected')).toBe('true');
    expect(saves()).toHaveLength(0);
  });

  it('closing the panel while the sheet is open drops the sheet and any pending search', async () => {
    await openManager();
    await type('spring');
    await h.events.emit('island-panel:closed');
    await settle(450);
    expect(searches(), 'the debounced search never fires after close').toHaveLength(0);
    await h.events.emit('island-panel:open');
    expect(screen.queryByRole('dialog', { name: 'Manage cities' })).toBeNull();
  });
});
