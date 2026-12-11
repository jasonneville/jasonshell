// Perf: opening Quick Commands (and the other anchored panels) used to await every other panel's hide one
// after another. Each hide is an independent native round trip, so the closes now start together and the
// show waits for all of them to settle. Ordering that must survive: search closes first (when it is first),
// a rejected hide never blocks the show, and a superseding transition still cancels a stale show.
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

type Deferred = { resolve(): void; reject(error: unknown): void; promise: Promise<void> };
function deferred(): Deferred {
  let resolve!: () => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<void>((res, rej) => { resolve = res; reject = rej; });
  return { resolve, reject, promise };
}

const mocks = vi.hoisted(() => {
  const names = ['audio', 'tray', 'terminal', 'command', 'calendar'] as const;
  return {
    names,
    hide: Object.fromEntries(names.map((name) => [name, vi.fn()])) as Record<(typeof names)[number], ReturnType<typeof vi.fn>>,
    show: Object.fromEntries(names.map((name) => [name, vi.fn()])) as Record<(typeof names)[number], ReturnType<typeof vi.fn>>,
    toggleStackPopup: vi.fn(),
    showStackPopup: vi.fn(),
    requestStackPopupClose: vi.fn(),
    showSettingsPanel: vi.fn()
  };
});

vi.mock('../../src/lib/audio', () => ({ AUDIO_PANEL_CLOSED_EVENT: 'audio:closed', hideAudioPanel: mocks.hide.audio, showAudioPanel: mocks.show.audio }));
vi.mock('../../src/lib/trayPanel', () => ({ TRAY_PANEL_CLOSED_EVENT: 'tray:closed', hideTrayPanel: mocks.hide.tray, showTrayPanel: mocks.show.tray }));
vi.mock('../../src/lib/terminalPanel', () => ({ TERMINAL_PANEL_CLOSED_EVENT: 'terminal:closed', hideTerminalPanel: mocks.hide.terminal, showTerminalPanel: mocks.show.terminal }));
vi.mock('../../src/lib/commandPanel', () => ({ COMMAND_PANEL_CLOSED_EVENT: 'command:closed', hideCommandPanel: mocks.hide.command, showCommandPanel: mocks.show.command }));
vi.mock('../../src/lib/calendarPanel', () => ({ CALENDAR_PANEL_CLOSED_EVENT: 'calendar:closed', hideCalendarPanel: mocks.hide.calendar, showCalendarPanel: mocks.show.calendar }));
vi.mock('../../src/lib/settingsPanel', () => ({ showSettingsPanel: mocks.showSettingsPanel }));
vi.mock('../../src/lib/stackPopup', () => ({
  showStackPopup: mocks.showStackPopup,
  requestStackPopupClose: mocks.requestStackPopupClose,
  toggleStackPopup: mocks.toggleStackPopup
}));

import { PanelsController, type AnchoredPanelKind, type PanelsDeps } from '../../src/features/top-bar/topBarPanels.svelte';

type Kind = (typeof mocks.names)[number];
const flush = async () => { for (let i = 0; i < 25; i += 1) await Promise.resolve(); };

let hides: Record<Kind, Deferred[]>;
let log: string[];
let closeSearch: ReturnType<typeof vi.fn>;
let searchGate: Deferred | null;
let searchOpen = false;
let panels: PanelsController;
const target = () => document.createElement('button');

beforeEach(() => {
  log = [];
  searchGate = null;
  searchOpen = false;
  hides = { audio: [], tray: [], terminal: [], command: [], calendar: [] };
  for (const kind of mocks.names) {
    mocks.hide[kind].mockReset().mockImplementation(() => {
      log.push(`hide:${kind}`);
      const gate = deferred();
      hides[kind].push(gate);
      return gate.promise;
    });
    mocks.show[kind].mockReset().mockImplementation(async () => { log.push(`show:${kind}`); });
  }
  mocks.toggleStackPopup.mockReset().mockResolvedValue(true);
  mocks.showStackPopup.mockReset().mockResolvedValue(undefined);
  mocks.requestStackPopupClose.mockReset().mockResolvedValue(undefined);
  mocks.showSettingsPanel.mockReset().mockResolvedValue(undefined);
  closeSearch = vi.fn(async () => {
    log.push('closeSearch:start');
    if (searchGate) await searchGate.promise;
    log.push('closeSearch:end');
  });
  const deps: PanelsDeps = {
    refs: {} as PanelsDeps['refs'],
    closeSearch: closeSearch as unknown as PanelsDeps['closeSearch'],
    isSearchOpen: () => searchOpen,
    reportSearchActionFailure: vi.fn(),
    searchActionErrorMessage: (prefix, error) => `${prefix}: ${String(error)}`,
    firstPinPath: () => undefined,
    isPinTarget: () => false
  };
  panels = new PanelsController(deps);
});
afterEach(() => { vi.restoreAllMocks(); });

const hideCalls = (kinds: readonly Kind[]) => kinds.map((kind) => mocks.hide[kind].mock.calls.length);
const resolveAll = (kinds: readonly Kind[]) => { for (const kind of kinds) for (const gate of hides[kind]) gate.resolve(); };
/** Keeps settling hides as they appear, so an implementation that closes serially still finishes (and fails on behaviour, not a timeout). */
async function drain(...pending: Promise<unknown>[]) {
  let done = false;
  const all = Promise.all(pending).then(() => { done = true; });
  for (let i = 0; i < 60 && !done; i += 1) { resolveAll(mocks.names); await flush(); }
  await all;
}

// -------------------------------------------------------------------------------------------- openCommand

const OTHERS_OF_COMMAND: readonly Kind[] = ['audio', 'tray', 'terminal', 'calendar'];

it('openCommand starts every other panel hide before any of them resolves, and shows only after all settle', async () => {
  const opening = panels.openCommand(target());
  await flush();

  expect(hideCalls(OTHERS_OF_COMMAND), 'all four hides in flight together').toEqual([1, 1, 1, 1]);
  expect(mocks.show.command).not.toHaveBeenCalled();

  // Settle all but one: still no show.
  hides.audio[0].resolve();
  hides.tray[0].resolve();
  hides.terminal[0].resolve();
  await flush();
  expect(mocks.show.command, 'one hide still pending').not.toHaveBeenCalled();

  hides.calendar[0].resolve();
  await opening;
  expect(mocks.show.command).toHaveBeenCalledTimes(1);
  expect(log.indexOf('show:command')).toBeGreaterThan(Math.max(...OTHERS_OF_COMMAND.map((kind) => log.indexOf(`hide:${kind}`))));
  expect(panels.commandOpen).toBe(true);
  expect(mocks.hide.command, 'never hides itself').not.toHaveBeenCalled();
});

it('openCommand still closes search before any panel hide when search did not ask for the command', async () => {
  searchGate = deferred();
  const opening = panels.openCommand(target());
  await flush();
  expect(closeSearch).toHaveBeenCalledTimes(1);
  expect(hideCalls(OTHERS_OF_COMMAND), 'no hide before search closed').toEqual([0, 0, 0, 0]);

  searchGate.resolve();
  await flush();
  expect(hideCalls(OTHERS_OF_COMMAND)).toEqual([1, 1, 1, 1]);
  resolveAll(OTHERS_OF_COMMAND);
  await opening;
  expect(log.indexOf('closeSearch:end')).toBeLessThan(log.indexOf('hide:audio'));
  expect(mocks.show.command).toHaveBeenCalledTimes(1);
});

it('openCommand for a search-chosen command keeps search open until the panel shows', async () => {
  const opening = panels.openCommand(target(), undefined, 'cmd-1');
  await flush();
  expect(closeSearch, 'search stays open while the other panels close').not.toHaveBeenCalled();
  expect(hideCalls(OTHERS_OF_COMMAND)).toEqual([1, 1, 1, 1]);
  resolveAll(OTHERS_OF_COMMAND);
  await opening;
  expect(mocks.show.command).toHaveBeenCalledWith(expect.objectContaining({ commandId: 'cmd-1' }));
  expect(log.indexOf('closeSearch:start')).toBeGreaterThan(log.indexOf('show:command'));
});

it('openCommand shows even when a hide rejects, after every hide settled', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => undefined);
  const opening = panels.openCommand(target());
  await flush();
  hides.terminal[0].reject(new Error('hide failed'));
  hides.audio[0].resolve();
  hides.tray[0].resolve();
  await flush();
  expect(mocks.show.command, 'calendar hide still pending').not.toHaveBeenCalled();
  hides.calendar[0].resolve();
  await opening;
  expect(mocks.show.command).toHaveBeenCalledTimes(1);
  expect(panels.terminalOpen).toBe(false);
});

it('a native close of the command panel during the closes cancels the stale show', async () => {
  const opening = panels.openCommand(target());
  await flush();
  expect(hideCalls(OTHERS_OF_COMMAND)).toEqual([1, 1, 1, 1]);
  panels.markClosed('command');
  resolveAll(OTHERS_OF_COMMAND);
  await opening;
  expect(mocks.show.command).not.toHaveBeenCalled();
  expect(panels.commandOpen).toBe(false);
});

it('a newer openCommand supersedes an older one that is still closing: exactly one show', async () => {
  const first = panels.openCommand(target());
  await flush();
  const second = panels.openCommand(target());
  await flush();
  await drain(first, second);
  expect(mocks.show.command).toHaveBeenCalledTimes(1);
});

it('a disposed controller never shows after the closes settle', async () => {
  const opening = panels.openCommand(target());
  await flush();
  panels.disposed = true;
  await drain(opening);
  expect(mocks.show.command).not.toHaveBeenCalled();
});

// -------------------------------------------------------------------------------------------- stack browser

it('opening the stack browser closes search first, then every panel hide runs together', async () => {
  searchGate = deferred();
  const all: readonly Kind[] = ['audio', 'tray', 'command', 'terminal', 'calendar'];
  const toggling = panels.toggleStackBrowser(target());
  await flush();
  expect(closeSearch).toHaveBeenCalledTimes(1);
  expect(hideCalls(all), 'search closes before any hide').toEqual([0, 0, 0, 0, 0]);
  searchGate.resolve();
  await flush();
  expect(hideCalls(all), 'all five hides in flight together').toEqual([1, 1, 1, 1, 1]);
  resolveAll(all);
  await toggling;
  expect(panels.stackBrowserOpen).toBe(true);
});

// -------------------------------------------------------------------------------------------- planned toggles

it('opening the tray closes an open search first, then the open panels together, then shows', async () => {
  searchGate = deferred();
  searchOpen = true;
  panels.audioOpen = true;
  panels.commandOpen = true;
  panels.terminalOpen = true;
  panels.calendarOpen = true;
  const closes: readonly Kind[] = ['audio', 'command', 'terminal', 'calendar'];
  const toggling = panels.toggle('tray', target());
  await flush();
  expect(hideCalls(closes)).toEqual([0, 0, 0, 0]);
  searchGate.resolve();
  await flush();
  expect(hideCalls(closes), 'all in flight before any resolves').toEqual([1, 1, 1, 1]);
  expect(mocks.show.tray).not.toHaveBeenCalled();
  resolveAll(closes);
  await toggling;
  expect(mocks.show.tray).toHaveBeenCalledTimes(1);
  expect(panels.trayOpen).toBe(true);
});

it('opening the calendar closes the open panels together and shows after all settle', async () => {
  panels.audioOpen = true;
  panels.trayOpen = true;
  panels.commandOpen = true;
  panels.terminalOpen = true;
  const closes: readonly Kind[] = ['audio', 'tray', 'command', 'terminal'];
  const toggling = panels.toggle('calendar', target());
  await flush();
  expect(hideCalls(closes)).toEqual([1, 1, 1, 1]);
  hides.audio[0].resolve();
  await flush();
  expect(mocks.show.calendar).not.toHaveBeenCalled();
  resolveAll(closes);
  await toggling;
  expect(mocks.show.calendar).toHaveBeenCalledTimes(1);
});

it('opening Sound hides only the panels marked open, together, then closes search, then shows', async () => {
  searchGate = deferred();
  searchOpen = true;
  panels.trayOpen = true;
  panels.calendarOpen = true;
  const open: readonly Kind[] = ['tray', 'calendar'];
  const toggling = panels.toggle('audio' as AnchoredPanelKind, target());
  await flush();
  expect(hideCalls(open), 'both open panels hide together').toEqual([1, 1]);
  expect(mocks.hide.command, 'a panel that is not open is not asked to hide').not.toHaveBeenCalled();
  expect(closeSearch, 'search closes after the other panels for Sound').not.toHaveBeenCalled();
  resolveAll(open);
  await flush();
  expect(closeSearch).toHaveBeenCalledTimes(1);
  expect(mocks.show.audio).not.toHaveBeenCalled();
  searchGate.resolve();
  await toggling;
  expect(mocks.show.audio).toHaveBeenCalledTimes(1);
  expect(log.indexOf('closeSearch:start')).toBeGreaterThan(Math.max(log.indexOf('hide:tray'), log.indexOf('hide:calendar')));
});

it('with search closed and nothing open, a planned toggle starts no hide and never touches search', async () => {
  for (const kind of ['tray', 'calendar', 'terminal'] as const) {
    await panels.toggle(kind, target());
    panels.markClosed(kind);
  }
  expect(closeSearch).not.toHaveBeenCalled();
  for (const kind of mocks.names) expect(mocks.hide[kind], kind).not.toHaveBeenCalled();
  expect(mocks.show.tray).toHaveBeenCalledTimes(1);
  expect(mocks.show.calendar).toHaveBeenCalledTimes(1);
  expect(mocks.show.terminal).toHaveBeenCalledTimes(1);
});
