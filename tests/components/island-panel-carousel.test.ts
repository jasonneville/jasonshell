import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { setUiStateClientForTests, uiState } from '../../src/lib/uiState';
import { createWeatherHarness, media, pinDate, stateWith, type WeatherHarness } from '../support/weatherPanelHarness';
import { NOW_MS, SEATTLE, TOKYO } from '../support/weatherFixtures';
import IslandPanelSurface from '../../src/components/IslandPanelSurface.svelte';
import { useDefaultWindow } from '../support/panelSize';

// Island panel carousel (direction G): Media, Weather + News tabs in the fixed 380x600 `island-panel` window.
//  * role="dialog" aria-label="Island hub". Header row (`data-testid="island-carousel-header"`): neighbour button
//    "Previous: Media" (absent on the first tab) | <h2> title (icon + tab name; the weather title also carries the active
//    city's current temperature, e.g. "20°") | "Next: Weather" (absent on the last tab). The carousel does not wrap.
//  * Below it `role="tablist" aria-label="Panel"` with one `role="tab"` per tab: accessible name "Media" / "Weather" (weather
//    appends ", 20°, Rain" once a forecast exists), `title="Media (1)"` / `"Weather (2)"`, `aria-selected`, `aria-controls` the
//    tabpanel, roving tabindex (selected 0, other -1). ArrowLeft/ArrowRight/Home/End move the selection AND focus.
//  * Exactly one `role="tabpanel"` is in the accessibility tree; its `aria-labelledby` is the <h2> id.
//  * Switching: click a tab or neighbour button; wheel over the header (deltaY > 0 next, < 0 previous, one step per gesture,
//    ~250 ms throttle); keys `1`/`2`, Ctrl+PageDown / Ctrl+PageUp anywhere in the panel unless focus is in an editable field.
//  * Opening tab: the `weather` UI-state section's `lastTab`, except Media when a session started playing (or a new track)
//    since the panel was last closed. Switching tabs persists `lastTab` through `save_weather_state`.
//  * Escape: innermost first (city manager, see island-panel-weather.test.ts), otherwise `hide_island_panel`.
//  * The `audio-peak` feed is held only while open AND Media tab AND playing AND motion allowed; the duotone backdrop only
//    paints on the Media tab; the `media` / `system-status` feeds stay held while open on either tab.
let h: WeatherHarness;

beforeEach(() => {
  useDefaultWindow(); // jsdom reports 1024x768: pin the default 380x600 flyout as the fallback panel size
  pinDate(NOW_MS);
  h = createWeatherHarness({ weather: stateWith([SEATTLE], { units: 'metric' }) });
});
afterEach(() => {
  h.stop();
  vi.restoreAllMocks();
  resetStateFeedsForTests();
  setUiStateClientForTests(null);
});

const dialog = () => screen.getByRole('dialog', { name: 'Island hub' });
const panelTabs = () => within(screen.getByRole('tablist', { name: 'Panel' }));
const mediaTab = () => panelTabs().getByRole('tab', { name: /^Media/ });
const weatherTab = () => panelTabs().getByRole('tab', { name: /^Weather/ });
const newsTab = () => panelTabs().getByRole('tab', { name: /^News/ });
const isNews = () => newsTab().getAttribute('aria-selected') === 'true';
const selected = () => panelTabs().getAllByRole('tab').filter((tab) => tab.getAttribute('aria-selected') === 'true').map((tab) => tab.textContent?.trim() || tab.getAttribute('aria-label'));
const isMedia = () => mediaTab().getAttribute('aria-selected') === 'true';
const isWeather = () => weatherTab().getAttribute('aria-selected') === 'true';
const header = () => screen.getByTestId('island-carousel-header');
const settle = (ms = 40) => new Promise((resolve) => setTimeout(resolve, ms));
const subs = (topic: string) => h.server.subscribers(topic).map((sub) => sub.label);
const saves = () => h.calls('save_weather_state');

async function open(waitForState = true) {
  if (waitForState) await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
  const view = render(IslandPanelSurface);
  await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
  await h.events.emit('island-panel:open');
  return view;
}
const reopen = async () => {
  await h.events.emit('island-panel:closed');
  await h.events.emit('island-panel:open');
};

describe('structure and semantics', () => {
  it('is one dialog named "Island hub" with a Panel tablist of exactly Media, Weather and News', async () => {
    await open();
    await screen.findByText('Song');
    expect(dialog()).toBeTruthy();
    const tabs = panelTabs().getAllByRole('tab');
    expect(tabs).toHaveLength(3);
    expect(tabs[0].getAttribute('aria-label') ?? tabs[0].textContent).toMatch(/^Media/);
    expect(tabs[1].getAttribute('aria-label') ?? tabs[1].textContent).toMatch(/^Weather/);
    expect(tabs[2].getAttribute('aria-label') ?? tabs[2].textContent).toMatch(/^News/);
    expect(tabs.every((tab) => tab.tagName === 'BUTTON' || tab.getAttribute('role') === 'tab')).toBe(true);
  });

  it('tabs carry their shortcut in the title and select exactly one', async () => {
    await open();
    await screen.findByText('Song');
    expect(mediaTab().getAttribute('title')).toBe('Media (1)');
    expect(weatherTab().getAttribute('title')).toBe('Weather (2)');
    expect(newsTab().getAttribute('title')).toBe('News (3)');
    expect(mediaTab().getAttribute('aria-selected')).toBe('true');
    expect(weatherTab().getAttribute('aria-selected')).toBe('false');
    expect(selected()).toHaveLength(1);
  });

  it('uses a roving tabindex: the selected tab is 0, the other -1, and it follows the selection', async () => {
    await open();
    await screen.findByText('Song');
    expect(mediaTab().tabIndex).toBe(0);
    expect(weatherTab().tabIndex).toBe(-1);
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(isWeather()).toBe(true));
    expect(weatherTab().tabIndex).toBe(0);
    expect(mediaTab().tabIndex).toBe(-1);
  });

  it('has exactly one tabpanel, labelled by the h2 title, and each tab controls it', async () => {
    await open();
    await screen.findByText('Song');
    const panel = screen.getByRole('tabpanel');
    expect(screen.getAllByRole('tabpanel')).toHaveLength(1);
    const heading = screen.getByRole('heading', { level: 2 });
    expect(heading.id).toBeTruthy();
    expect(panel.getAttribute('aria-labelledby')).toBe(heading.id);
    expect(heading.textContent).toContain('Media');
    expect(mediaTab().getAttribute('aria-controls')).toBe(panel.id);
    expect(panel.id).toBeTruthy();
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(screen.getByRole('heading', { level: 2 }).textContent).toContain('Weather'));
    expect(screen.getAllByRole('tabpanel')).toHaveLength(1);
    const next = screen.getByRole('tabpanel');
    expect(next.getAttribute('aria-labelledby')).toBe(screen.getByRole('heading', { level: 2 }).id);
    expect(weatherTab().getAttribute('aria-controls')).toBe(next.id);
  });

  it('the Media title carries no weather peek; the Weather title shows the active city temperature', async () => {
    await open();
    await screen.findByText('Song');
    expect(screen.getByRole('heading', { level: 2 }).textContent?.trim()).toBe('Media');
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(screen.getByRole('heading', { level: 2 }).textContent).toContain('20°'));
    expect(weatherTab().getAttribute('aria-label')).toMatch(/^Weather, 20°, Rain$/);
  });
});

describe('neighbour buttons', () => {
  it('Media shows only "Next: Weather"; Weather shows both neighbours; News only "Previous: Weather" (no wrapping)', async () => {
    await open();
    await screen.findByText('Song');
    expect(within(header()).queryByRole('button', { name: /^Previous/ })).toBeNull();
    expect(within(header()).getByRole('button', { name: 'Next: Weather' })).toBeTruthy();
    await fireEvent.click(within(header()).getByRole('button', { name: 'Next: Weather' }));
    await waitFor(() => expect(isWeather()).toBe(true));
    expect(within(header()).getByRole('button', { name: 'Next: News' })).toBeTruthy();
    expect(within(header()).getByRole('button', { name: 'Previous: Media' })).toBeTruthy();
    await fireEvent.click(within(header()).getByRole('button', { name: 'Next: News' }));
    await waitFor(() => expect(isNews()).toBe(true));
    expect(within(header()).queryByRole('button', { name: /^Next/ })).toBeNull();
    expect(within(header()).getByRole('button', { name: 'Previous: Weather' })).toBeTruthy();
    await fireEvent.click(within(header()).getByRole('button', { name: 'Previous: Weather' }));
    await waitFor(() => expect(isWeather()).toBe(true));
    await fireEvent.click(within(header()).getByRole('button', { name: 'Previous: Media' }));
    await waitFor(() => expect(isMedia()).toBe(true));
    expect(within(header()).queryByRole('button', { name: /^Previous/ })).toBeNull();
  });
});

describe('switching', () => {
  it('clicking a tab selects it; clicking the selected tab is a no-op', async () => {
    await open();
    await screen.findByText('Song');
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(isWeather()).toBe(true));
    await fireEvent.click(weatherTab());
    expect(isWeather()).toBe(true);
    await fireEvent.click(mediaTab());
    await waitFor(() => expect(isMedia()).toBe(true));
    expect(selected()).toHaveLength(1);
  });

  it('ArrowRight / ArrowLeft / End / Home in the tablist move selection and focus, clamped without wrapping', async () => {
    await open();
    await screen.findByText('Song');
    mediaTab().focus();
    await fireEvent.keyDown(mediaTab(), { key: 'ArrowLeft' });
    expect(isMedia()).toBe(true);
    await fireEvent.keyDown(mediaTab(), { key: 'ArrowRight' });
    await waitFor(() => expect(isWeather()).toBe(true));
    await waitFor(() => expect(document.activeElement).toBe(weatherTab()));
    await fireEvent.keyDown(weatherTab(), { key: 'ArrowRight' });
    await waitFor(() => expect(isNews()).toBe(true));
    await waitFor(() => expect(document.activeElement).toBe(newsTab()));
    await fireEvent.keyDown(newsTab(), { key: 'ArrowRight' });
    expect(isNews()).toBe(true);
    await fireEvent.keyDown(newsTab(), { key: 'Home' });
    await waitFor(() => expect(isMedia()).toBe(true));
    await waitFor(() => expect(document.activeElement).toBe(mediaTab()));
    await fireEvent.keyDown(mediaTab(), { key: 'End' });
    await waitFor(() => expect(isNews()).toBe(true));
    await fireEvent.keyDown(newsTab(), { key: 'ArrowLeft' });
    await waitFor(() => expect(isWeather()).toBe(true));
    await fireEvent.keyDown(weatherTab(), { key: 'ArrowLeft' });
    await waitFor(() => expect(isMedia()).toBe(true));
  });

  it('digit keys 1, 2 and 3 jump to the tab; other digits do nothing', async () => {
    await open();
    await screen.findByText('Song');
    await fireEvent.keyDown(dialog(), { key: '2' });
    await waitFor(() => expect(isWeather()).toBe(true));
    await fireEvent.keyDown(dialog(), { key: '3' });
    await waitFor(() => expect(isNews()).toBe(true));
    await fireEvent.keyDown(dialog(), { key: '1' });
    await waitFor(() => expect(isMedia()).toBe(true));
    for (const key of ['0', '4', '9']) {
      await fireEvent.keyDown(dialog(), { key });
      expect(isMedia(), key).toBe(true);
    }
  });

  it('Ctrl+PageDown goes next and Ctrl+PageUp goes previous, clamped; plain PageDown does nothing', async () => {
    await open();
    await screen.findByText('Song');
    await fireEvent.keyDown(dialog(), { key: 'PageDown' });
    expect(isMedia()).toBe(true);
    await fireEvent.keyDown(dialog(), { key: 'PageDown', ctrlKey: true });
    await waitFor(() => expect(isWeather()).toBe(true));
    await fireEvent.keyDown(dialog(), { key: 'PageDown', ctrlKey: true });
    await waitFor(() => expect(isNews()).toBe(true));
    await fireEvent.keyDown(dialog(), { key: 'PageDown', ctrlKey: true });
    expect(isNews()).toBe(true);
    await fireEvent.keyDown(dialog(), { key: 'PageUp', ctrlKey: true });
    await waitFor(() => expect(isWeather()).toBe(true));
    await fireEvent.keyDown(dialog(), { key: 'PageUp', ctrlKey: true });
    await waitFor(() => expect(isMedia()).toBe(true));
    await fireEvent.keyDown(dialog(), { key: 'PageUp', ctrlKey: true });
    expect(isMedia()).toBe(true);
  });

  it('shortcuts work from a focused transport button (keys bubble through the panel)', async () => {
    await open();
    await screen.findByText('Song');
    const next = within(screen.getByRole('tabpanel')).getByRole('button', { name: 'Next track' });
    next.focus();
    await fireEvent.keyDown(next, { key: '2' });
    await waitFor(() => expect(isWeather()).toBe(true));
  });

  it.each([
    ['input', () => document.createElement('input')],
    ['textarea', () => document.createElement('textarea')],
    ['select', () => document.createElement('select')]
  ])('digit and Ctrl+Page keys are ignored while focus is in a %s', async (_name, create) => {
    await open();
    await screen.findByText('Song');
    const field = create() as HTMLElement;
    dialog().appendChild(field);
    field.focus();
    await fireEvent.keyDown(field, { key: '2' });
    await fireEvent.keyDown(field, { key: 'PageDown', ctrlKey: true });
    await settle(60);
    expect(isMedia()).toBe(true);
    field.remove();
  });

  it('wheel over the header steps once per gesture (deltaY > 0 next, < 0 previous) with a ~250 ms throttle', async () => {
    await open();
    await screen.findByText('Song');
    await fireEvent.wheel(header(), { deltaY: 120 });
    await waitFor(() => expect(isWeather()).toBe(true));
    await fireEvent.wheel(header(), { deltaY: -120 });
    await fireEvent.wheel(header(), { deltaY: -120 });
    expect(isWeather(), 'a second event inside the throttle window is ignored').toBe(true);
    await settle(320);
    await fireEvent.wheel(header(), { deltaY: -120 });
    await waitFor(() => expect(isMedia()).toBe(true));
    await settle(320);
    await fireEvent.wheel(header(), { deltaY: -120 });
    expect(isMedia(), 'clamped at the first tab').toBe(true);
  });

  it('wheel over the tab body does not switch tabs', async () => {
    await open();
    await screen.findByText('Song');
    await fireEvent.wheel(screen.getByRole('tabpanel'), { deltaY: 120 });
    await settle(60);
    expect(isMedia()).toBe(true);
  });

  it('only one tabpanel is ever in the tree while switching quickly back and forth', async () => {
    await open();
    await screen.findByText('Song');
    for (let i = 0; i < 4; i += 1) {
      await fireEvent.keyDown(dialog(), { key: i % 2 === 0 ? '2' : '1' });
    }
    await settle(300);
    expect(screen.getAllByRole('tabpanel')).toHaveLength(1);
    expect(isMedia()).toBe(true);
  });
});

describe('remembered tab', () => {
  it('opens on Media by default and persists the last tab through save_weather_state (never save_ui_state)', async () => {
    await open();
    await screen.findByText('Song');
    expect(isMedia()).toBe(true);
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(saves().some((call) => call.value?.lastTab === 'weather')).toBe(true));
    const last = saves().at(-1)!;
    expect(last.value.version).toBe(1);
    expect(last.value.cities.map((city: { id: string }) => city.id)).toEqual([SEATTLE.id]);
    expect(last.value.units).toBe('metric');
    expect(Object.keys(last).sort()).toEqual(['expectedRevision', 'value']);
    expect(last.expectedRevision === null || typeof last.expectedRevision === 'number').toBe(true);
    await waitFor(() => expect(h.stored()?.lastTab).toBe('weather'));
    expect(h.calls('save_ui_state')).toHaveLength(0);
    await fireEvent.click(mediaTab());
    await waitFor(() => expect(h.stored()?.lastTab).toBe('media'));
    expect(h.calls('save_ui_state')).toHaveLength(0);
  });

  it('opens on the persisted lastTab (weather) and the next open follows the in-memory last tab', async () => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'weather' }));
    await open();
    await waitFor(() => expect(isWeather()).toBe(true));
    await fireEvent.click(mediaTab());
    await waitFor(() => expect(isMedia()).toBe(true));
    await reopen();
    await waitFor(() => expect(isMedia()).toBe(true));
  });

  it('opens on Media when a session started playing since the panel was closed', async () => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'weather' }));
    h.server.publish('media', media({ status: 'paused' }));
    await open();
    await waitFor(() => expect(isWeather()).toBe(true));
    await waitFor(() => expect(h.server.ackCalls.some((call) => call.topic === 'media')).toBe(true));
    await h.events.emit('island-panel:closed');
    h.server.publish('media', media({ status: 'playing' }));
    await h.events.emit('island-panel:open');
    await waitFor(() => expect(isMedia()).toBe(true));
  });

  it('opens on Media when a different track started playing since close', async () => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'weather' }));
    await open();
    await waitFor(() => expect(isWeather()).toBe(true));
    await waitFor(() => expect(h.server.ackCalls.some((call) => call.topic === 'media')).toBe(true));
    await h.events.emit('island-panel:closed');
    h.server.publish('media', media({ title: 'Another song', status: 'playing' }));
    await h.events.emit('island-panel:open');
    await waitFor(() => expect(isMedia()).toBe(true));
  });

  it('keeps the weather tab on reopen when the same track is still playing or nothing started', async () => {
    await open();
    await screen.findByText('Song');
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(isWeather()).toBe(true));
    await reopen();
    await waitFor(() => expect(isWeather()).toBe(true));
    await h.events.emit('island-panel:closed');
    h.server.publish('media', media(null));
    await h.events.emit('island-panel:open');
    await waitFor(() => expect(isWeather()).toBe(true));
  });

  it('a corrupt lastTab in the section opens on Media', async () => {
    h.seed({ ...stateWith([SEATTLE]), lastTab: 'maps' } as never);
    await open();
    await screen.findByText('Song');
    expect(isMedia()).toBe(true);
  });

  it('lastTab news opens on News, and choosing News persists it through save_weather_state', async () => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'news' }));
    await open();
    await waitFor(() => expect(isNews()).toBe(true));
    await fireEvent.click(mediaTab());
    await waitFor(() => expect(isMedia()).toBe(true));
    await fireEvent.click(newsTab());
    await waitFor(() => expect(isNews()).toBe(true));
    await waitFor(() => expect(saves().at(-1)?.value?.lastTab).toBe('news'));
  });
});

describe('Escape', () => {
  it('hides the panel from either tab when no sheet is open', async () => {
    await open();
    await screen.findByText('Song');
    await fireEvent.keyDown(dialog(), { key: 'Escape' });
    await waitFor(() => expect(h.ipc.callsOf('hide_island_panel' as never)).toHaveLength(1));
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(isWeather()).toBe(true));
    await fireEvent.keyDown(dialog(), { key: 'Escape' });
    await waitFor(() => expect(h.ipc.callsOf('hide_island_panel' as never)).toHaveLength(2));
  });
});

describe('feeds follow the active tab', () => {
  it('holds audio-peak only on the Media tab while playing', async () => {
    await open();
    await screen.findByText('Song');
    await waitFor(() => expect(subs('audio-peak')).toEqual(['island-panel']));
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(subs('audio-peak')).toEqual([]));
    await fireEvent.click(mediaTab());
    await waitFor(() => expect(subs('audio-peak')).toEqual(['island-panel']));
  });

  it('opening directly on Weather never subscribes to audio-peak, but media and system-status stay held', async () => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'weather' }));
    await open();
    await waitFor(() => expect(isWeather()).toBe(true));
    await waitFor(() => expect(subs('media')).toEqual(['island-panel']));
    await waitFor(() => expect(subs('system-status')).toEqual(['island-panel']));
    await settle(80);
    expect(subs('audio-peak')).toEqual([]);
    expect(h.server.subscribeCalls.filter((call) => call.topic === 'audio-peak')).toHaveLength(0);
  });

  it('the duotone backdrop paints only on the Media tab; the Weather tab has no media backdrop', async () => {
    await open();
    await screen.findByText('Song');
    expect(screen.queryByTestId('island-backdrop')).toBeTruthy();
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(isWeather()).toBe(true));
    await waitFor(() => expect(screen.queryByTestId('island-backdrop')).toBeNull());
    await fireEvent.click(mediaTab());
    await waitFor(() => expect(screen.queryByTestId('island-backdrop')).toBeTruthy());
  });

  it('system-status rings stay on the Media tab only; a Weather tab has no CPU/RAM rings', async () => {
    await open();
    await screen.findByText('Song');
    expect(screen.getByTestId('island-ring-cpu')).toBeTruthy();
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(isWeather()).toBe(true));
    expect(screen.queryByTestId('island-ring-cpu')).toBeNull();
    expect(screen.queryByTestId('island-ring-ram')).toBeNull();
  });

  it('closing releases every feed whichever tab is active, and reopening on Weather resubscribes', async () => {
    h.seed(stateWith([SEATTLE, TOKYO], { units: 'metric', lastTab: 'weather' }));
    await open();
    await waitFor(() => expect(subs('media')).toEqual(['island-panel']));
    await h.events.emit('island-panel:closed');
    await waitFor(() => expect(subs('media')).toEqual([]));
    await waitFor(() => expect(subs('system-status')).toEqual([]));
    expect(subs('audio-peak')).toEqual([]);
    await h.events.emit('island-panel:open');
    await waitFor(() => expect(subs('media')).toEqual(['island-panel']));
  });
});

describe('save before load', () => {
  // `ui-state` not yet delivered is NOT the same as "section absent in a loaded snapshot": until the first snapshot has
  // arrived the panel does not know the saved cities, so a write would overwrite them with the empty default.
  it('makes no save_weather_state call before the first ui-state snapshot, then saves with the loaded cities and revision', async () => {
    h.stop();
    h = createWeatherHarness({ weather: stateWith([SEATTLE, TOKYO], { units: 'metric', lastTab: 'media' }), holdUiState: true });
    render(IslandPanelSurface);
    await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
    await h.events.emit('island-panel:open');
    await screen.findByText('Song');
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(isWeather()).toBe(true));
    await fireEvent.keyDown(dialog(), { key: '1' });
    await waitFor(() => expect(isMedia()).toBe(true));
    await fireEvent.keyDown(dialog(), { key: '2' });
    await waitFor(() => expect(isWeather()).toBe(true));
    const add = screen.queryByRole('button', { name: 'Add a city' });
    if (add) {
      await fireEvent.click(add);
      const search = await screen.findByRole('searchbox', { name: 'Search cities' });
      await fireEvent.input(search, { target: { value: 'sea' } });
      const result = await screen.findByRole('button', { name: /^Add Seattle/ }).catch(() => null);
      if (result) await fireEvent.click(result);
    }
    await settle(350);
    expect(saves(), 'nothing is written while the saved state is unknown').toHaveLength(0);
    expect(h.stored()?.cities).toHaveLength(2);

    h.releaseUiState();
    await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
    await settle(150);
    if (!saves().length) {
      await fireEvent.click(mediaTab());
      await waitFor(() => expect(isMedia()).toBe(true));
    }
    await waitFor(() => expect(saves().length).toBeGreaterThan(0));
    const last = saves().at(-1)!;
    expect(last.value.cities.map((city: { id: string }) => city.id)).toEqual([SEATTLE.id, TOKYO.id]);
    expect(last.value.units).toBe('metric');
    expect(saves()[0].expectedRevision, 'the first write names the loaded revision').toBe(1);
    for (const call of saves()) expect(call.value.cities).toHaveLength(2);
    expect(h.stored()?.cities.map((city) => city.id)).toEqual([SEATTLE.id, TOKYO.id]);
  });

  it('a loaded snapshot whose weather section is absent may save the default, with a null or zero expectedRevision', async () => {
    h.stop();
    h = createWeatherHarness({ weather: null });
    render(IslandPanelSurface);
    await waitFor(() => expect(uiState().snapshot).not.toBeNull());
    await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
    await h.events.emit('island-panel:open');
    await screen.findByText('Song');
    await fireEvent.click(weatherTab());
    await waitFor(() => expect(saves().some((call) => call.value?.lastTab === 'weather')).toBe(true));
    const first = saves()[0];
    expect(first.expectedRevision === null || first.expectedRevision === 0).toBe(true);
    expect(first.value.cities).toEqual([]);
  });
});

// Pill -> panel: `show_island_panel { tab }` reaches the panel as the `island-panel:open` payload `{ tab }` (null/absent when
// the pill sent none). A valid tab OVERRIDES the remembered-tab rule (lastTab / "media started since close").
describe('open payload tab', () => {
  async function openWith(payload: unknown) {
    const view = render(IslandPanelSurface);
    await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
    await h.events.emit('island-panel:open', payload);
    return view;
  }

  it('{ tab: "weather" } opens Weather even when lastTab is media', async () => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'media' }));
    await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
    await openWith({ tab: 'weather' });
    await waitFor(() => expect(isWeather()).toBe(true));
    expect(isMedia()).toBe(false);
  });

  it('{ tab: "media" } opens Media even when lastTab is weather', async () => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'weather' }));
    await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
    await openWith({ tab: 'media' });
    await waitFor(() => expect(isMedia()).toBe(true));
  });

  it('an explicit tab beats "a session started playing since close" on a reopen', async () => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'weather' }));
    h.server.publish('media', media({ status: 'paused' }));
    await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
    await openWith({ tab: 'weather' });
    await waitFor(() => expect(isWeather()).toBe(true));
    await waitFor(() => expect(h.server.ackCalls.some((call) => call.topic === 'media')).toBe(true));
    await h.events.emit('island-panel:closed');
    h.server.publish('media', media({ title: 'Another song', status: 'playing' }));
    await h.events.emit('island-panel:open', { tab: 'weather' });
    await waitFor(() => expect(isWeather()).toBe(true));
    await settle(60);
    expect(isWeather()).toBe(true);
  });

  it.each([[undefined], [null], [{}], [{ tab: null }]])('payload %j keeps the openingTab rule (lastTab weather -> Weather)', async (payload) => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'weather' }));
    await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
    await openWith(payload);
    await waitFor(() => expect(isWeather()).toBe(true));
  });

  it('absent tab still opens Media when a session started playing since close', async () => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'weather' }));
    h.server.publish('media', media({ status: 'paused' }));
    await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
    await openWith(null);
    await waitFor(() => expect(isWeather()).toBe(true));
    await waitFor(() => expect(h.server.ackCalls.some((call) => call.topic === 'media')).toBe(true));
    await h.events.emit('island-panel:closed');
    h.server.publish('media', media({ status: 'playing' }));
    await h.events.emit('island-panel:open', { tab: null });
    await waitFor(() => expect(isMedia()).toBe(true));
  });

  it.each([[{ tab: 'maps' }], [{ tab: 7 }], [{ tab: '' }], ['weather']])('a corrupt payload %j is ignored (lastTab media -> Media)', async (payload) => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'media' }));
    await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
    await openWith(payload);
    await screen.findByText('Song');
    expect(isMedia()).toBe(true);
  });

  it('the tab from the pill is not written back as a UI-state save by itself', async () => {
    h.seed(stateWith([SEATTLE], { units: 'metric', lastTab: 'media' }));
    await waitFor(() => expect(uiState().section('weather' as never)?.revision).toBe(h.revision()));
    await openWith({ tab: 'weather' });
    await waitFor(() => expect(isWeather()).toBe(true));
    await settle(80);
    expect(h.calls('save_ui_state')).toHaveLength(0);
  });
});
