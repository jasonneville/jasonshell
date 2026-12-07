import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { installTopBarEnv, searchResponse, searchRow, type TopBarEnv } from '../support/topBarHarness';

// TopBar is also the search controller: it owns the query, the engine calls and what the Search panel shows.
// Behaviour characterization through the @tauri-apps/api boundary only (invoke ledger + event bus).
vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

const APP = { kind: 'openApp', path: 'C:\\Apps\\Chrome.lnk' };
const WINDOW = { hwnd: '42', title: 'Notes', processName: 'Notepad', processId: 1, iconUrl: 'http://icon.localhost/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa', isActive: false, isMinimized: false, activityState: 'idle', attentionState: 'idle', toastCount: 0 };
let env: TopBarEnv;

beforeEach(() => { env = installTopBarEnv(); });

async function mount(options: { open?: boolean } = {}) {
  render(TopBar);
  const button = await screen.findByRole('button', { name: 'Open search' });
  await waitFor(() => expect(env.events.listenerCount('search-panel:query')).toBe(1));
  // Settings are the `settings` feed's first frame: loaded once the bar acknowledged it.
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await waitFor(() => expect(env.feed.subscribers('stack-pins').map((sub) => sub.label)).toEqual(['top-bar']));
  await waitFor(() => expect(env.feed.subscribers('taskbar-windows').map((sub) => sub.label)).toEqual(['top-bar']));
  if (options.open) {
    await fireEvent.click(button);
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('true'));
  }
  return button;
}
const type = (query: string, inputSequence: number) => env.events.emit('search-panel:query', { query, inputSequence });
const engineCalls = () => env.ipc.argsOf('search_engine').map((args) => args.request as { query: string; sequence: number; limit: number; presentation: string });
const lastPublished = () => env.published().at(-1)!;
const completePublished = () => env.published().filter((payload) => payload.phase === 'complete');
/** Selection-only moves travel as `publish_search_panel_selection`; the effective selection is the latest of it and a full payload. */
const lastSelected = () => {
  for (const call of [...env.ipc.calls].reverse()) {
    if (call.command === 'publish_search_panel_selection') return (call.args as { selection: { index: number } }).selection.index;
    if (call.command === 'publish_search_panel') return (call.args as { payload: { selectedIndex: number } }).payload.selectedIndex;
  }
  return undefined;
};
const settle = (ms = 20) => new Promise((resolve) => setTimeout(resolve, ms));
const engineReturns = (rows: Record<string, unknown>[]) => env.ipc.on('search_engine', (args) => searchResponse(args.request as never, rows) as never);

describe('opening and closing Search', () => {
  it('opens centered by default: asks the shell for the centered panel with a size and marks the control expanded', async () => {
    const button = await mount();
    await fireEvent.click(button);
    await waitFor(() => expect(env.commands()).toContain('show_centered_search_panel'));
    const { request } = env.ipc.argsOf('show_centered_search_panel')[0] as { request: { width: number; height: number } };
    expect(request.width).toBeGreaterThan(0);
    expect(request.height).toBeGreaterThan(0);
    expect(button.getAttribute('aria-expanded')).toBe('true');
    expect(env.commands()).not.toContain('show_search_panel');
  });

  it('anchored (topRight) mode shows the panel anchored to the search control instead', async () => {
    env = installTopBarEnv({ settings: { ui: { searchMode: 'topRight' } } });
    await mount();
    await type('abc', 1);
    await waitFor(() => expect(env.commands()).toContain('show_search_panel'));
    const { request } = env.ipc.argsOf('show_search_panel')[0] as { request: { anchorLeft: number; anchorWidth: number } };
    expect(typeof request.anchorLeft).toBe('number');
    expect(typeof request.anchorWidth).toBe('number');
    expect(env.commands()).not.toContain('show_centered_search_panel');
    await waitFor(() => expect(lastPublished().presentation).toBe('anchored'));
  });

  it('the bar drops its bottom rule (search-panel-docked) only while the anchored panel is open', async () => {
    env = installTopBarEnv({ settings: { ui: { searchMode: 'topRight' } } });
    const button = await mount();
    const bar = document.querySelector('.top-bar')!;
    expect(bar.classList.contains('search-panel-docked')).toBe(false);
    await type('abc', 1);
    await waitFor(() => expect(env.commands()).toContain('show_search_panel'));
    await waitFor(() => expect(bar.classList.contains('search-panel-docked')).toBe(true));
    await env.events.emit('search-panel:closed');
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('false'));
    await waitFor(() => expect(bar.classList.contains('search-panel-docked')).toBe(false));
    // Reopen, then close through the hotkey-free Escape path.
    await type('abd', 2);
    await waitFor(() => expect(bar.classList.contains('search-panel-docked')).toBe(true));
    await env.events.emit('search-panel:key', 'Escape');
    await waitFor(() => expect(bar.classList.contains('search-panel-docked')).toBe(false));
  });

  it('the bar never docks for the centered panel, whether opened from the button or the hotkey', async () => {
    const button = await mount();
    const bar = document.querySelector('.top-bar')!;
    await fireEvent.click(button);
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('true'));
    expect(env.commands()).toContain('show_centered_search_panel');
    expect(bar.classList.contains('search-panel-docked')).toBe(false);
    await env.events.emit('search-panel:closed');
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('false'));
    await env.events.emit('search:toggle-centered');
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('true'));
    expect(bar.classList.contains('search-panel-docked')).toBe(false);
  });

  it('the search hotkey toggles: first press opens centered, second press blanks then hides', async () => {
    const button = await mount();
    await env.events.emit('search:toggle-centered');
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('true'));
    expect(env.commands()).toContain('show_centered_search_panel');
    await env.events.emit('search:toggle-centered');
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('false'));
    await waitFor(() => expect(env.commands()).toContain('hide_search_panel'));
    const list = env.commands();
    expect(list.lastIndexOf('publish_search_panel')).toBeLessThan(list.lastIndexOf('hide_search_panel'));
    expect(lastPublished()).toMatchObject({ query: '', results: [], statusMessage: 'Search is ready' });
  });

  it('typing into an already open centered panel does not re-show the native window', async () => {
    await mount({ open: true });
    await waitFor(() => expect(env.ipc.callsOf('show_centered_search_panel')).toHaveLength(1));
    await type('x', 1);
    await waitFor(() => expect(engineCalls()).toHaveLength(1));
    expect(env.ipc.callsOf('show_centered_search_panel')).toHaveLength(1);
  });

  it('typing from the panel while closed opens it', async () => {
    const button = await mount();
    await type('chr', 1);
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('true'));
    expect(env.commands()).toContain('show_centered_search_panel');
  });

  it('the panel closed event collapses the control and clears the state without hiding again', async () => {
    engineReturns([searchRow('app:chrome', 'app', APP)]);
    const button = await mount({ open: true });
    await type('chr', 1);
    await waitFor(() => expect(completePublished().at(-1)?.results).toHaveLength(1));
    const hides = env.ipc.callsOf('hide_search_panel').length;
    await env.events.emit('search-panel:closed');
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('false'));
    expect(env.ipc.callsOf('hide_search_panel')).toHaveLength(hides);
    // Reopening starts from a blank state.
    await fireEvent.click(button);
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('true'));
    await waitFor(() => expect(lastPublished()).toMatchObject({ query: '', results: [] }));
  });

  it('an engine response that arrives after Search was closed is never published', async () => {
    let release!: () => void;
    env.ipc.on('search_engine', async (args) => {
      await new Promise<void>((resolve) => { release = resolve; });
      return searchResponse(args.request as never, [searchRow('app:chrome', 'app', APP)]) as never;
    });
    const button = await mount({ open: true });
    await type('chr', 1);
    await waitFor(() => expect(engineCalls()).toHaveLength(1));
    await fireEvent.click(button); // close
    await waitFor(() => expect(button.getAttribute('aria-expanded')).toBe('false'));
    release();
    await settle();
    expect(env.published().some((payload) => (payload.results ?? []).length > 0)).toBe(false);
    expect(lastPublished()).toMatchObject({ query: '', results: [] });
  });

  it('a pointer press outside the bar closes Search; a press on the search control itself does not', async () => {
    const button = await mount({ open: true });
    await fireEvent.pointerDown(button);
    await settle(10);
    expect(env.commands()).not.toContain('hide_search_panel');
    await fireEvent.pointerDown(document.body);
    await waitFor(() => expect(env.commands()).toContain('hide_search_panel'));
  });
});

describe('query typing and the engine', () => {
  it('publishes a typing payload immediately, then calls the engine and publishes the complete result set', async () => {
    engineReturns([searchRow('app:chrome', 'app', APP, { title: 'Chrome' })]);
    await mount({ open: true });
    await type('chr', 1);
    await waitFor(() => expect(env.published().some((p) => p.phase === 'typing' && p.query === 'chr')).toBe(true));
    await waitFor(() => expect(completePublished().at(-1)?.results?.[0]?.title).toBe('Chrome'));
    const [request] = engineCalls();
    expect(request).toMatchObject({ query: 'chr', limit: 50, presentation: 'centered' });
    expect(Number.isInteger(request.sequence)).toBe(true);
    const complete = completePublished().at(-1)!;
    expect(complete.query).toBe('chr');
    expect(complete.sequence).toBe(request.sequence);
  });

  it('passes the open windows known to the shell as engine context', async () => {
    env.feed.publish('taskbar-windows', { windows: [WINDOW] });
    engineReturns([]);
    await mount({ open: true });
    await type('not', 1);
    await waitFor(() => expect(engineCalls()).toHaveLength(1));
    const context = (env.ipc.argsOf('search_engine')[0].request as any).context;
    expect(context.openWindows).toEqual([{ id: '42', title: 'Notes', appName: 'Notepad', iconUrl: 'http://icon.localhost/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' }]);
  });

  it('only the latest query wins: a slow response for an older query is dropped', async () => {
    const pending = new Map<string, () => void>();
    env.ipc.on('search_engine', (args) => {
      const request = args.request as { query: string; sequence: number };
      const rows = [searchRow(`app:${request.query}`, 'app', APP, { title: `Result for ${request.query}` })];
      if (request.query !== 'a') return searchResponse(request, rows) as never;
      return new Promise((resolve) => { pending.set('a', () => resolve(searchResponse(request, rows))); }) as never;
    });
    await mount({ open: true });
    await type('a', 1);
    await waitFor(() => expect(pending.has('a')).toBe(true));
    await type('ab', 2);
    await waitFor(() => expect(completePublished().at(-1)?.query).toBe('ab'));
    pending.get('a')!();
    await settle();
    expect(completePublished().map((p) => p.query)).not.toContain('a');
    expect(lastPublished().query).toBe('ab');
    expect(lastPublished().results[0].title).toBe('Result for ab');
  });

  it('input sequence numbers must increase: a replayed or older panel input is ignored', async () => {
    engineReturns([]);
    await mount({ open: true });
    await type('first', 5);
    await waitFor(() => expect(engineCalls().map((c) => c.query)).toEqual(['first']));
    await type('older', 4);
    await type('replay', 5);
    await settle();
    expect(engineCalls().map((c) => c.query)).toEqual(['first']);
    await type('newer', 6);
    await waitFor(() => expect(engineCalls().map((c) => c.query)).toEqual(['first', 'newer']));
  });

  it.each([
    ['missing inputSequence', { query: 'x' }],
    ['non-string query', { query: 3, inputSequence: 9 }],
    ['negative sequence', { query: 'x', inputSequence: -1 }],
    ['null payload', null]
  ])('a malformed query payload (%s) is ignored', async (_name, payload) => {
    await mount({ open: true });
    await env.events.emit('search-panel:query', payload);
    await settle();
    expect(engineCalls()).toHaveLength(0);
  });

  it('an empty or whitespace query publishes a blank result set and never calls the engine', async () => {
    engineReturns([searchRow('app:c', 'app', APP)]);
    await mount({ open: true });
    await type('chr', 1);
    await waitFor(() => expect(completePublished().at(-1)?.results).toHaveLength(1));
    const before = engineCalls().length;
    await type('   ', 2);
    await waitFor(() => expect(lastPublished().results).toEqual([]));
    expect(engineCalls()).toHaveLength(before);
    expect(lastPublished().statusMessage).toBe('Search is ready');
  });

  it('an engine failure reports Search unavailable instead of stale results', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    env.ipc.on('search_engine', () => { throw new Error('boom'); });
    await mount({ open: true });
    await type('chr', 1);
    await waitFor(() => expect(env.published().some((p) => p.phase === 'error')).toBe(true));
    expect(env.published().find((p) => p.phase === 'error')!.statusMessage).toBe('Search unavailable');
    errors.mockRestore();
  });

  it('a malformed engine response is treated as a failure', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    env.ipc.on('search_engine', () => ({ nonsense: true }) as never);
    await mount({ open: true });
    await type('chr', 1);
    await waitFor(() => expect(env.published().some((p) => p.phase === 'error')).toBe(true));
    errors.mockRestore();
  });
});

describe('progressive engine events', () => {
  const progress = (query: string, sequence: number, phase: string, rows: Record<string, unknown>[]) => ({
    query, sequence, phase, results: rows, statusMessage: 'working', generatedAt: '2026-11-23T10:00:00.000Z'
  });
  async function typeAndHold() {
    env.ipc.on('search_engine', () => new Promise(() => undefined) as never);
    await mount({ open: true });
    await type('chr', 1);
    await waitFor(() => expect(engineCalls()).toHaveLength(1));
    return engineCalls()[0];
  }

  it('interim results for the active query are published with their phase before the final response', async () => {
    const request = await typeAndHold();
    await env.events.emit('search-engine:progress', progress('chr', request.sequence, 'local', [searchRow('app:chrome', 'app', APP, { title: 'Chrome' })]));
    await waitFor(() => expect(env.published().some((p) => p.phase === 'local' && p.results.length === 1)).toBe(true));
    expect(env.published().find((p) => p.phase === 'local')!.query).toBe('chr');
  });

  it('progress for another query or an older sequence is ignored', async () => {
    const request = await typeAndHold();
    const before = env.published().length;
    await env.events.emit('search-engine:progress', progress('other', request.sequence, 'local', [searchRow('app:x', 'app', APP)]));
    await env.events.emit('search-engine:progress', progress('chr', request.sequence - 1, 'local', [searchRow('app:x', 'app', APP)]));
    await settle();
    expect(env.published().slice(before).some((p) => p.results.length > 0)).toBe(false);
  });
});

describe('keyboard navigation relayed from the panel', () => {
  const rows = [
    searchRow('app:one', 'app', { kind: 'openApp', path: 'C:\\Apps\\One.lnk' }, { title: 'One', recordKey: 'app:one' }),
    searchRow('app:two', 'app', { kind: 'openApp', path: 'C:\\Apps\\Two.lnk' }, { title: 'Two', recordKey: 'app:two', score: 400 })
  ];
  async function withResults() {
    engineReturns(rows);
    await mount({ open: true });
    await type('o', 1);
    await waitFor(() => expect(completePublished().at(-1)?.results).toHaveLength(2));
  }
  const key = (name: string) => env.events.emit('search-panel:key', name);

  it('ArrowDown/ArrowUp move the published selection and stay inside the result list', async () => {
    await withResults();
    expect(completePublished().at(-1)!.selectedIndex).toBe(0);
    const fullBefore = env.published().length;
    await key('ArrowDown');
    await waitFor(() => expect(lastSelected()).toBe(1));
    await key('ArrowDown');
    await key('ArrowDown');
    expect(lastSelected()).toBe(1);
    await key('ArrowUp');
    await waitFor(() => expect(lastSelected()).toBe(0));
    await key('ArrowUp');
    expect(lastSelected()).toBe(0);
    expect(env.published(), 'selection moves send no full payload').toHaveLength(fullBefore);
    expect(env.ipc.argsOf('publish_search_panel_selection').at(0)).toMatchObject({ selection: { index: 1, recordKey: 'app:two' } });
  });

  it('Enter activates the selected row and closes the panel', async () => {
    await withResults();
    await key('ArrowDown');
    await waitFor(() => expect(lastSelected()).toBe(1));
    await key('Enter');
    await waitFor(() => expect(env.ipc.argsOf('launch_app_path')).toEqual([{ path: 'C:\\Apps\\Two.lnk' }]));
    await waitFor(() => expect(env.commands()).toContain('hide_search_panel'));
  });

  it('Escape closes the panel with a blank publish before the native hide', async () => {
    await withResults();
    await key('Escape');
    await waitFor(() => expect(env.commands()).toContain('hide_search_panel'));
    expect(lastPublished()).toMatchObject({ query: '', results: [] });
  });

  it('unrelated keys do nothing', async () => {
    await withResults();
    const before = env.ipc.calls.length;
    await key('a');
    await settle(10);
    expect(env.ipc.calls).toHaveLength(before);
  });

  it('a row selected by the panel (hover/click) is kept and Enter then activates that row', async () => {
    await withResults();
    await env.events.emit('search-panel:select', { id: 'app:two', recordKey: 'app:two', resultIndex: 1 });
    await waitFor(() => expect(lastSelected()).toBe(1));
    await env.events.emit('search-panel:key', 'Enter');
    await waitFor(() => expect(env.ipc.argsOf('launch_app_path')).toEqual([{ path: 'C:\\Apps\\Two.lnk' }]));
  });
});

describe('activation per provider', () => {
  async function activateRow(row: Record<string, unknown>) {
    engineReturns([row]);
    await mount({ open: true });
    await type('q', 1);
    await waitFor(() => expect(completePublished().at(-1)?.results).toHaveLength(1));
    await env.events.emit('search-panel:activate', { id: row.id, recordKey: row.recordKey, resultIndex: 0 });
  }
  const none = (...commands: string[]) => { for (const c of commands) expect(env.ipc.callsOf(c as never), c).toHaveLength(0); };

  it('an app with a path launches that path and closes the panel', async () => {
    await activateRow(searchRow('app:chrome', 'app', APP));
    await waitFor(() => expect(env.ipc.argsOf('launch_app_path')).toEqual([{ path: 'C:\\Apps\\Chrome.lnk' }]));
    await waitFor(() => expect(env.commands()).toContain('hide_search_panel'));
    none('open_shell_path');
  });

  it('a successful activation resets the whole search state through the normal close path', async () => {
    await activateRow(searchRow('app:chrome', 'app', APP));
    await waitFor(() => expect(env.commands()).toContain('hide_search_panel'));
    expect(lastPublished()).toMatchObject({ query: '', results: [], selectedIndex: 0, statusMessage: 'Search is ready' });
    const list = env.commands();
    expect(list.lastIndexOf('publish_search_panel')).toBeLessThan(list.lastIndexOf('hide_search_panel'));
  });

  it('an Everything file is opened through the shell path command', async () => {
    await activateRow(searchRow('file:r', 'file', { kind: 'openFile', path: 'C:\\data\\report.docx' }, { providerId: 'everything' }));
    await waitFor(() => expect(env.ipc.argsOf('open_shell_path')).toEqual([{ path: 'C:\\data\\report.docx' }]));
    none('launch_app_path');
  });

  it('a folder row opens its path', async () => {
    await activateRow(searchRow('folder:d', 'folder', { kind: 'openFolder', path: 'C:\\data' }, { providerId: 'localFolders' }));
    await waitFor(() => expect(env.ipc.argsOf('open_shell_path')).toEqual([{ path: 'C:\\data' }]));
  });

  it('an open window row activates that window handle', async () => {
    env.feed.publish('taskbar-windows', { windows: [WINDOW] });
    await activateRow(searchRow('window:42', 'window', { kind: 'focusWindow', windowId: '42' }, { providerId: 'openWindows' }));
    await waitFor(() => expect(env.ipc.callsOf('activate_task_window')).toHaveLength(1));
    expect(env.ipc.argsOf('activate_task_window')[0]).toMatchObject({ hwnd: '42' });
  });

  it('a Windows Settings row opens its ms-settings URI through the shell', async () => {
    await activateRow(searchRow('setting:display', 'setting', { kind: 'openSetting', uri: 'ms-settings:display' }, { providerId: 'settings' }));
    await waitFor(() => expect(env.ipc.argsOf('open_shell_path')).toEqual([{ path: 'ms-settings:display' }]));
  });

  it('a control panel row runs control.exe with its arguments', async () => {
    await activateRow(searchRow('cp:display', 'setting', { kind: 'runControlPanel', executable: 'control.exe', args: ['Microsoft.Display'] }, { providerId: 'settings' }));
    await waitFor(() => expect(env.ipc.argsOf('run_control_panel')).toEqual([{ args: ['Microsoft.Display'] }]));
  });

  it('the open settings command row (the old Control Plane row) opens Settings and closes Search', async () => {
    await activateRow(searchRow('command:open-settings', 'command', { kind: 'runCommand', commandId: 'command:open-settings' }, { providerId: 'commands' }));
    await waitFor(() => expect(env.commands()).toContain('show_settings_panel'));
    await waitFor(() => expect(env.commands()).toContain('hide_search_panel'));
    none('show_control_plane');
  });

  it('the hide-search command row just closes Search', async () => {
    await activateRow(searchRow('command:hide-search', 'command', { kind: 'runCommand', commandId: 'command:hide-search' }, { providerId: 'commands' }));
    await waitFor(() => expect(env.commands()).toContain('hide_search_panel'));
    none('show_settings_panel', 'launch_app_path', 'open_shell_path');
  });

  it('activating an id the panel no longer has changes nothing', async () => {
    engineReturns([searchRow('app:chrome', 'app', APP)]);
    await mount({ open: true });
    await type('q', 1);
    await waitFor(() => expect(completePublished().at(-1)?.results).toHaveLength(1));
    const hides = env.ipc.callsOf('hide_search_panel').length;
    await env.events.emit('search-panel:activate', { id: 'app:ghost' });
    await settle();
    none('launch_app_path', 'open_shell_path');
    expect(env.ipc.callsOf('hide_search_panel')).toHaveLength(hides);
  });
});

describe('search-panel pin folder and index refresh', () => {
  it('pin-folder from the panel pins the folder and the pin shows in the rail', async () => {
    await mount({ open: true });
    await env.events.emit('search-panel:pin-folder', 'C:\\work\\proj');
    await waitFor(() => expect(env.ipc.argsOf('pin_stack_folder')).toEqual([{ path: 'C:\\work\\proj' }]));
    expect(await screen.findByRole('button', { name: 'Open pinned folder proj' })).toBeTruthy();
  });

  const refreshed = (generatedAtEpochSecs: number) => ({ providerId: 'apps', entryCount: 5, generatedAtEpochSecs });

  it('an app index refresh re-runs the active query once per generation', async () => {
    engineReturns([]);
    await mount({ open: true });
    await type('chr', 1);
    await waitFor(() => expect(engineCalls()).toHaveLength(1));
    await env.events.emit('search-index:refreshed', refreshed(100));
    await waitFor(() => expect(engineCalls()).toHaveLength(2));
    expect(engineCalls()[1].query).toBe('chr');
    await env.events.emit('search-index:refreshed', refreshed(100));
    await env.events.emit('search-index:refreshed', refreshed(99));
    await settle(30);
    expect(engineCalls()).toHaveLength(2);
  });

  it('refresh while closed, for other providers, or malformed does not search', async () => {
    engineReturns([]);
    await mount();
    await env.events.emit('search-index:refreshed', refreshed(200));
    await env.events.emit('search-index:refreshed', { providerId: 'settings', entryCount: 1, generatedAtEpochSecs: 300 });
    await env.events.emit('search-index:refreshed', { nope: true });
    await settle(30);
    expect(engineCalls()).toHaveLength(0);
  });
});
