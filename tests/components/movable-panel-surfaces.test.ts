// Every movable surface wires the shared chrome: grab dots first in the header, a state chip before the close control, the five
// symmetric rails as a SIBLING of the panel root, `js-movable-panel` on the root, and it places itself from
// `panel-geometry:placed`. Surfaces covered here: speech-history-panel, process-manager, command-panel, search-panel (centered
// only), island-panel. terminal-panel: movable-panel-terminal.test.ts; settings-panel: movable-panel-settings.test.ts.
// Precondition assertions ("the surface mounted") pass today; the movable assertions are RED until the surfaces are migrated.
import { render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { setUiStateClientForTests } from '../../src/lib/uiState';
import { createFakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { createWeatherHarness, stateWith, type WeatherHarness } from '../support/weatherPanelHarness';
import { SEATTLE } from '../support/weatherFixtures';
import { geometry } from '../support/movablePanelHarness';
import { tauriMocks } from './setup';
import SpeechHistoryPanelSurface from '../../src/components/SpeechHistoryPanelSurface.svelte';
import ProcessManagerSurface from '../../src/components/ProcessManagerSurface.svelte';
import CommandPanelSurface from '../../src/components/CommandPanelSurface.svelte';
import SearchPanelSurface from '../../src/components/SearchPanelSurface.svelte';
import IslandPanelSurface from '../../src/components/IslandPanelSurface.svelte';
import { context } from './fixtures/system-info';

const PLACED = 'panel-geometry:placed';

type Listener = (event: { payload: unknown }) => void;
let listeners: Map<string, Listener[]>;
const emit = async (name: string, payload: unknown = undefined) => { for (const listener of listeners.get(name) ?? []) listener({ payload }); await Promise.resolve(); };
function captureListeners() {
  listeners = new Map();
  tauriMocks().listen.mockImplementation(async (name: string, callback: Listener) => {
    listeners.set(name, [...(listeners.get(name) ?? []), callback]);
    return vi.fn();
  });
}

/** The shared chrome contract, asserted on one mounted surface. `root` is the movable panel element, `header` its drag handle. */
function expectMovable(rootSelector: string, label: string, options: { noChip?: boolean } = {}) {
  const root = document.querySelector<HTMLElement>(rootSelector);
  expect(root, `${label}: panel root ${rootSelector} mounted`).not.toBeNull();
  const movable = document.querySelector<HTMLElement>('.js-movable-panel');
  expect(movable, `${label}: .js-movable-panel root`).not.toBeNull();
  expect(movable!.classList.contains('grab-header'), `${label}: grab-header`).toBe(true);
  const handle = document.querySelector<HTMLElement>('.ph');
  expect(handle, `${label}: a header carries the .ph handle class`).not.toBeNull();
  expect(movable!.contains(handle!), `${label}: handle inside root`).toBe(true);
  const dots = handle!.querySelector('.grab-dots');
  expect(dots, `${label}: grab dots in the header`).not.toBeNull();
  expect(dots!.getAttribute('aria-hidden')).toBe('true');
  expect(handle!.firstElementChild, `${label}: grab dots are first in the header`).toBe(dots);
  const chip = handle!.querySelector('.chip.state');
  if (options.noChip) expect(chip, `${label}: no state chip in the header`).toBeNull();
  else {
    expect(chip, `${label}: state chip in the header`).not.toBeNull();
    expect(chip!.textContent?.trim(), `${label}: a fresh, docked panel at its default size reads Default`).toBe('Default');
  }
  const rails = [...document.querySelectorAll<HTMLElement>('.h')].map((rail) => rail.dataset.dir);
  expect(rails.sort(), `${label}: five symmetric rails`).toEqual(['b', 'bl', 'br', 'l', 'r']);
  const railParent = document.querySelector('.h')!.parentElement!;
  expect(movable!.contains(railParent), `${label}: the chrome is not inside the movable root`).toBe(false);
  expect(railParent.contains(movable!), `${label}: the chrome does not wrap the movable root`).toBe(false);
  expect(document.querySelector('.readout')?.getAttribute('aria-hidden')).toBe('true');
  expect(document.querySelector('.sr')?.getAttribute('aria-live')).toBe('polite');
  expect(document.querySelectorAll('[role="button"][aria-label^="Resize"], button[aria-label^="Resize"]').length, `${label}: no legacy grip buttons`).toBe(0);
  return { root: movable!, handle: handle!, chip };
}

beforeEach(() => {
  resetStateFeedsForTests();
  captureListeners();
});
afterEach(() => { resetStateFeedsForTests(); setUiStateClientForTests(null); });

describe('speech-history-panel', () => {
  it('renders grab dots, the state chip and the chrome sibling in its header', async () => {
    const ipc = createMockIpc({ hide_speech_history_panel: () => undefined });
    const server = createFakeStateFeed({ 'speech-history': [] });
    const events = createMockEvents();
    tauriMocks().invoke.mockImplementation(server.wrap(ipc.invoke as never, 'speech-history-panel'));
    tauriMocks().listen.mockImplementation(events.listen);
    render(SpeechHistoryPanelSurface);
    await waitFor(() => expect(events.listenerCount('speech-history-panel:open')).toBe(1));
    await events.emit('speech-history-panel:open');
    expect(screen.getByRole('dialog', { name: 'Speech history' })).toBeTruthy();
    expectMovable('.speech-history-panel', 'speech-history-panel');
    await waitFor(() => expect(events.listenerCount(PLACED)).toBeGreaterThanOrEqual(1));
  });
});

describe('process-manager', () => {
  it('renders grab dots, the state chip and the chrome sibling in its header', async () => {
    tauriMocks().invoke.mockImplementation(() => new Promise(() => {}));
    render(ProcessManagerSurface);
    await waitFor(() => expect(listeners.size).toBeGreaterThanOrEqual(2));
    await emit('process-manager:open', { focusPid: null, context: context() });
    expect(screen.getByLabelText('Process manager')).toBeTruthy();
    expectMovable('.process-manager-surface', 'process-manager');
    expect(listeners.has(PLACED), 'listens for panel-geometry:placed').toBe(true);
  });
});

describe('command-panel', () => {
  it('renders grab dots, the state chip and the chrome sibling in its header; the old list-resize grip is untouched', async () => {
    const feed = createFakeStateFeed({ 'quick-command-history': [] });
    tauriMocks().invoke.mockImplementation(feed.wrap(async (command: string) => {
      if (command === 'load_shell_settings') return { quickCommands: { entries: [], history: [], orderVersion: 1, listWidth: 180 } };
      return null;
    }, 'command-panel'));
    render(CommandPanelSurface);
    await waitFor(() => expect(document.querySelector('.command-panel')).not.toBeNull());
    expect(screen.getByRole('button', { name: 'Resize saved commands pane' }), 'the in-panel list divider is not a window resize').toBeTruthy();
    expectMovable('.command-panel', 'command-panel');
    expect(listeners.has(PLACED), 'listens for panel-geometry:placed').toBe(true);
  });
});

describe('search-panel', () => {
  const payload = (presentation: 'centered' | 'anchored') => ({ query: '', results: [], selectedIndex: -1, statusMessage: '', presentation });

  it('centered presentation renders the strip header (grab dots, chip, close) and the chrome', async () => {
    tauriMocks().invoke.mockImplementation(async (command: string) => (command === 'get_search_panel_payload' ? payload('centered') : null));
    render(SearchPanelSurface);
    await waitFor(() => expect(document.querySelector('.search-panel')).not.toBeNull());
    await waitFor(() => expect(document.querySelector('.ph.ph-strip')).not.toBeNull());
    const { handle } = expectMovable('.search-panel', 'search-panel (centered)');
    expect(handle.classList.contains('ph-strip')).toBe(true);
    const order = [...handle.children].map((child) => child.className.split(' ').filter((name) => ['grab-dots', 'pt', 'sp', 'chip', 'ib'].includes(name))[0]);
    expect(order).toEqual(['grab-dots', 'pt', 'sp', 'chip', 'ib']);
    expect(handle.querySelector('.ib.close')).not.toBeNull();
    expect(handle.querySelector('.chip.state svg path')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Resize search panel' }), 'the old bottom-right grip is gone').toBeNull();
  });

  it('anchored presentation is fixed: no chrome, no grab dots, no chip, no movable root', async () => {
    tauriMocks().invoke.mockImplementation(async (command: string) => (command === 'get_search_panel_payload' ? payload('anchored') : null));
    render(SearchPanelSurface);
    await waitFor(() => expect(document.querySelector('.search-panel')).not.toBeNull());
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(document.querySelector('.search-panel-docked')).not.toBeNull();
    expect(document.querySelector('.js-movable-panel')).toBeNull();
    expect(document.querySelector('.grab-dots')).toBeNull();
    expect(document.querySelector('.chip.state')).toBeNull();
    expect(document.querySelector('.h')).toBeNull();
    expect(document.querySelector('.readout')).toBeNull();
  });
});

describe('island-panel', () => {
  let h: WeatherHarness;
  beforeEach(() => { h = createWeatherHarness({ weather: stateWith([SEATTLE], { units: 'metric', lastTab: 'media' }) }); });
  afterEach(() => h.stop());

  it('the carousel header is the handle; grab dots and chrome render with no state chip; the old grip and size tag are gone', async () => {
    h.server.publish('media', { session: { appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing', canPlayPause: true, canNext: true, canPrevious: true } });
    render(IslandPanelSurface);
    await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
    await h.events.emit('island-panel:open');
    expect(screen.getByRole('dialog', { name: 'Media and weather' })).toBeTruthy();
    const { handle } = expectMovable('#island-panel', 'island-panel', { noChip: true });
    expect(handle.classList.contains('island-carousel-header')).toBe(true);
    expect(document.querySelector('button[aria-label^="Resize panel"]')).toBeNull();
    expect(screen.queryByTestId('island-size-tag')).toBeNull();
    expect(document.querySelector('.chip.state')).toBeNull();
    await waitFor(() => expect(h.events.listenerCount(PLACED)).toBeGreaterThanOrEqual(1));
  });

  it('shows no chip when Rust had to move the restored position, and has no close button of its own', async () => {
    render(IslandPanelSurface);
    await waitFor(() => expect(h.events.listenerCount('island-panel:open')).toBe(1));
    await h.events.emit('island-panel:open');
    await waitFor(() => expect(h.events.listenerCount(PLACED)).toBeGreaterThanOrEqual(1));
    await h.events.emit(PLACED, geometry({ centerX: 240, docked: false, adjusted: true, width: 380, height: 600, bounds: { minWidth: 380, minHeight: 600, maxWidth: 1600, maxHeight: 1200, defaultWidth: 380, defaultHeight: 600 } }));
    await h.events.emit(PLACED, geometry({ centerX: 240, docked: false, adjusted: true, width: 380, height: 600, bounds: { minWidth: 380, minHeight: 600, maxWidth: 1600, maxHeight: 1200, defaultWidth: 380, defaultHeight: 600 } }));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(document.querySelector('.chip.state')).toBeNull();
    expect(document.querySelector('.island-carousel-header')!.querySelector('.ib.close')).toBeNull();
  });
});
