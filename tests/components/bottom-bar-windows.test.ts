import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import BottomBar from '../../src/components/BottomBar.svelte';
import { installBottomBarEnv, win, type BottomBarEnv, type TaskWindow } from '../support/bottomBarHarness';
import { pointerEvent, stubSiblingRects } from '../support/topBarHarness';

// Task strip behaviour: rendering/grouping from snapshots, activate/minimize, hover preview request ids, task context
// menus, group reorder with click suppression, strip keyboard and overflow summary.
let env: BottomBarEnv;
let restoreRects: () => void = () => undefined;

beforeEach(() => { env = installBottomBarEnv({ windows: [win('1', { processName: 'Alpha', title: 'Doc A' }), win('2', { processName: 'Beta', title: 'Doc B', isActive: true })] }); });
afterEach(() => restoreRects());

async function mount(windows?: TaskWindow[]) {
  if (windows) env = installBottomBarEnv({ windows });
  render(BottomBar);
  await waitFor(() => expect(env.events.listenerCount('taskbar:windows-snapshot')).toBe(1));
  await waitFor(() => expect(env.commands()).toContain('list_open_task_windows'));
  await waitFor(() => expect(env.commands()).toContain('list_pinned_taskbar_apps'));
  await waitFor(() => expect(env.commands()).toContain('load_shell_settings'));
  await new Promise((resolve) => setTimeout(resolve, 20));
  env.ipc.reset();
}
const settle = (ms = 20) => new Promise((resolve) => setTimeout(resolve, ms));
const count = (command: string) => env.ipc.callsOf(command as never).length;
const tile = (title: string) => screen.getByRole('button', { name: new RegExp(title) });
const group = (label: RegExp | string) => screen.getByRole('group', { name: label });
const groupLabels = () => screen.getAllByRole('group').map((element) => element.getAttribute('aria-label'));
/** Visual left-to-right order. Group order is expressed with a flex `order` style, the only channel for it. */
const visualOrder = () => screen.getAllByRole('group')
  .map((element) => ({ label: element.getAttribute('aria-label') ?? '', order: Number.parseInt((element as HTMLElement).style.order || '0', 10) }))
  .sort((a, b) => a.order - b.order).map((entry) => entry.label.split(',')[0]);

describe('rendering from backend and snapshots', () => {
  it('lists each open window as a button inside a group named with its state', async () => {
    await mount();
    expect(screen.getByRole('toolbar', { name: 'Open windows' })).toBeTruthy();
    expect(groupLabels()).toEqual(['Alpha, 1 window', 'Beta, 1 window, active']);
    expect(tile('Doc A')).toBeTruthy();
    expect(tile('Doc B')).toBeTruthy();
  });

  it('shows an explanatory message when nothing is open and when the backend fails', async () => {
    await mount([]);
    expect(await screen.findByText('No open task windows')).toBeTruthy();
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    env = installBottomBarEnv();
    env.ipc.on('list_open_task_windows', () => { throw new Error('unavailable'); });
    render(BottomBar);
    expect(await screen.findAllByText('Open windows unavailable')).not.toHaveLength(0);
    errors.mockRestore();
  });

  it('a newer snapshot replaces the strip; an equal or older sequence is ignored', async () => {
    await mount();
    await env.snapshot([win('3', { processName: 'Gamma', title: 'Doc C' })], 10);
    await waitFor(() => expect(groupLabels()).toEqual(['Gamma, 1 window']));
    await env.snapshot([win('1', { processName: 'Alpha' })], 10);
    await env.snapshot([win('1', { processName: 'Alpha' })], 9);
    await settle();
    expect(groupLabels()).toEqual(['Gamma, 1 window']);
    await env.snapshot([win('1', { processName: 'Alpha', title: 'Doc A' })], 11);
    await waitFor(() => expect(groupLabels()).toEqual(['Alpha, 1 window']));
  });

  it('windows of the same process share one group with a window count badge', async () => {
    await mount([win('1', { processName: 'Editor', title: 'a.txt' }), win('2', { processName: 'Editor', title: 'b.txt', isActive: true }), win('3', { processName: 'Other' })]);
    expect(groupLabels().sort()).toEqual(['Editor, 2 windows, active', 'Other, 1 window'].sort());
    const editor = group(/^Editor/);
    expect(within(editor).getByLabelText('2 windows')).toBeTruthy();
    // Two or more windows collapse into a single capsule button.
    expect(within(editor).getAllByRole('button')).toHaveLength(1);
  });

  it('group names expose minimized, toast, attention and activity state', async () => {
    await mount([
      win('1', { processName: 'Min', isMinimized: true }),
      win('2', { processName: 'Toast', toastCount: 2 }),
      win('3', { processName: 'Attn', attentionState: 'requested' }),
      win('4', { processName: 'Powershell', activityState: 'busy', title: 'Running' })
    ]);
    const labels = groupLabels();
    expect(labels).toContain('Min, 1 window, minimized');
    expect(labels).toContain('Toast, 1 window, 2 toasts, needs attention');
    expect(labels).toContain('Attn, 1 window, needs attention');
    expect(labels.find((label) => label?.startsWith('Powershell'))).toBeTruthy();
  });

  it('an active window never shows needs-attention even with a pending toast', async () => {
    await mount([win('1', { processName: 'Chat', isActive: true, toastCount: 3, attentionState: 'requested' })]);
    expect(groupLabels()).toEqual(['Chat, 1 window, active']);
  });

  it('the refresh-windows event asks the shell to re-publish the windows', async () => {
    await mount();
    await env.events.emit('taskbar:refresh-windows');
    await waitFor(() => expect(count('request_taskbar_windows_refresh')).toBe(1));
  });

  it('a window without a title falls back to its process name', async () => {
    await mount([win('1', { processName: 'Untitled', title: '' })]);
    expect(screen.getByRole('button', { name: /Untitled/ })).toBeTruthy();
  });
});

describe('activate and minimize', () => {
  it('clicking an inactive window asks the shell to bring it to front without minimizing', async () => {
    await mount();
    await fireEvent.click(tile('Doc A'));
    await waitFor(() => expect(env.ipc.argsOf('activate_task_window')).toEqual([{ hwnd: '1', minimizeIfActive: false }]));
    await waitFor(() => expect(count('request_taskbar_windows_refresh')).toBe(1));
  });

  it('clicking the active window requests minimize and the strip reflects it immediately', async () => {
    await mount();
    await fireEvent.click(tile('Doc B'));
    await waitFor(() => expect(env.ipc.argsOf('activate_task_window')).toEqual([{ hwnd: '2', minimizeIfActive: true }]));
    await waitFor(() => expect(groupLabels()).toContain('Beta, 1 window, minimized'));
  });

  it('a pointer press and release activates once and swallows the click that follows', async () => {
    await mount();
    const doc = tile('Doc A');
    await fireEvent(doc, pointerEvent('pointerdown', { x: 10 }));
    await fireEvent(doc, pointerEvent('pointerup', { x: 10 }));
    await waitFor(() => expect(count('activate_task_window')).toBe(1));
    await fireEvent.click(doc, { detail: 1 });
    await settle();
    expect(count('activate_task_window')).toBe(1);
  });

  it('only one activation runs at a time', async () => {
    let release!: () => void;
    await mount();
    env.ipc.on('activate_task_window', () => new Promise<void>((resolve) => { release = resolve; }) as never);
    await fireEvent.click(tile('Doc A'));
    await waitFor(() => expect(count('activate_task_window')).toBe(1));
    await fireEvent.click(tile('Doc B'));
    expect(count('activate_task_window')).toBe(1);
    release();
    await waitFor(() => expect(count('request_taskbar_windows_refresh')).toBe(1));
  });

  it('a failed activation reloads the real window list instead of pretending it worked', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    env.ipc.on('activate_task_window', () => { throw new Error('access denied'); });
    await fireEvent.click(tile('Doc A'));
    await waitFor(() => expect(count('list_open_task_windows')).toBe(1));
    expect(count('request_taskbar_windows_refresh')).toBe(0);
    errors.mockRestore();
  });

  it('activation hides any hover preview first', async () => {
    await mount();
    await fireEvent.click(tile('Doc A'));
    await waitFor(() => expect(count('activate_task_window')).toBe(1));
    const list = env.commands();
    expect(list.indexOf('hide_task_window_preview')).toBeGreaterThanOrEqual(0);
    expect(list.indexOf('hide_task_window_preview')).toBeLessThan(list.indexOf('activate_task_window'));
  });
});

describe('hover preview', () => {
  const showRequests = () => env.ipc.argsOf('show_task_window_preview').map((args) => args.request as Record<string, any>);
  const hideRequests = () => env.ipc.argsOf('hide_task_window_preview').map((args) => args.requestId as number);

  it('hovering a window shows its preview after the dwell delay with a freshly allocated request id', async () => {
    await mount();
    await fireEvent.mouseEnter(tile('Doc A'));
    expect(showRequests()).toHaveLength(0);
    await waitFor(() => expect(showRequests()).toHaveLength(1));
    expect(showRequests()[0]).toMatchObject({ hwnd: '1', title: 'Doc A', processName: 'Alpha', isMinimized: false });
    expect(typeof showRequests()[0].anchorLeft).toBe('number');
    expect(typeof showRequests()[0].anchorWidth).toBe('number');
    expect(Number.isSafeInteger(showRequests()[0].requestId)).toBe(true);
    expect(showRequests()[0].requestId).toBeGreaterThan(0);
  });

  it('the request id comes from the shared native allocator and is used verbatim for the show', async () => {
    let next = 41;
    await mount();
    env.ipc.on('allocate_task_preview_request_id', () => ++next);
    await fireEvent.mouseEnter(tile('Doc A'));
    await waitFor(() => expect(showRequests()).toHaveLength(1));
    expect(showRequests()[0].requestId).toBe(42);
    const list = env.commands();
    expect(list.indexOf('allocate_task_preview_request_id')).toBeLessThan(list.indexOf('show_task_window_preview'));
  });

  it('moving to another window before the delay replaces the pending preview: only the latest is shown', async () => {
    await mount();
    await fireEvent.mouseEnter(tile('Doc A'));
    await fireEvent.mouseLeave(tile('Doc A'));
    await fireEvent.mouseEnter(tile('Doc B'));
    await waitFor(() => expect(showRequests()).toHaveLength(1));
    await settle(300);
    expect(showRequests().map((request) => request.hwnd)).toEqual(['2']);
  });

  it('request ids strictly increase across successive previews and hides', async () => {
    await mount();
    await fireEvent.mouseEnter(tile('Doc A'));
    await waitFor(() => expect(showRequests()).toHaveLength(1));
    await fireEvent.mouseLeave(tile('Doc A'));
    await waitFor(() => expect(hideRequests()).toHaveLength(1));
    await fireEvent.mouseEnter(tile('Doc B'));
    await waitFor(() => expect(showRequests()).toHaveLength(2));
    const ids = [showRequests()[0].requestId, hideRequests()[0], showRequests()[1].requestId];
    expect(ids[1]).toBeGreaterThan(ids[0]);
    expect(ids[2]).toBeGreaterThan(ids[1]);
  });

  it('leaving a window hides the preview after a short grace period; re-entering the preview cancels the hide', async () => {
    await mount();
    await fireEvent.mouseEnter(tile('Doc A'));
    await waitFor(() => expect(showRequests()).toHaveLength(1));
    await fireEvent.mouseLeave(tile('Doc A'));
    await env.events.emit('task-preview:hover-enter', { source: 'preview' });
    await settle(300);
    expect(hideRequests()).toHaveLength(0);
    await fireEvent.mouseLeave(tile('Doc A'));
    await waitFor(() => expect(hideRequests()).toHaveLength(1));
  });

  it('a hide request from the preview window hides immediately or on schedule as asked', async () => {
    await mount();
    await env.events.emit('task-preview:hide-request', { mode: 'immediate' });
    await waitFor(() => expect(hideRequests()).toHaveLength(1));
    await env.events.emit('task-preview:hide-request', { mode: 'schedule' });
    await waitFor(() => expect(hideRequests()).toHaveLength(2));
  });

  it('opening the context menu hides the preview', async () => {
    await mount();
    await fireEvent.contextMenu(tile('Doc A'), { clientX: 5, clientY: 5 });
    await waitFor(() => expect(count('show_context_menu_overlay')).toBe(1));
    expect(count('hide_task_window_preview')).toBeGreaterThan(0);
  });

  it('a failed preview show is contained and does not disturb the strip', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    env.ipc.on('show_task_window_preview', () => { throw new Error('gone'); });
    await fireEvent.mouseEnter(tile('Doc A'));
    await waitFor(() => expect(count('show_task_window_preview')).toBe(1));
    expect(groupLabels()).toHaveLength(2);
    errors.mockRestore();
  });
});

describe('task window context menu', () => {
  async function openMenu(title = 'Doc A') {
    const before = count('show_context_menu_overlay');
    await fireEvent.contextMenu(tile(title), { clientX: 40, clientY: 700 });
    await waitFor(() => expect(count('show_context_menu_overlay')).toBeGreaterThan(before));
    return env.ipc.argsOf('show_context_menu_overlay').at(-1)!.request as Record<string, any>;
  }
  const select = (request: Record<string, any>, action: string, overrides: Record<string, unknown> = {}) =>
    env.events.emit('context-menu-overlay:select', { source: request.source, kind: request.kind, token: request.token, action, ...overrides });
  const actions = () => env.ipc.argsOf('run_task_window_action').map((args) => args.request);

  it('right-click requests the shared overlay for that window with its state and a presentation-only process id', async () => {
    await mount([win('1', { processName: 'Alpha', title: 'Doc A', isMinimized: true })]);
    const request = await openMenu();
    expect(request).toMatchObject({ source: 'bottom-bar', kind: 'task-window', x: 40, y: 700, isMinimized: true, processId: 1001 });
    expect(request.token.length).toBeGreaterThan(0);
    expect(actions()).toEqual([]);
  });

  it.each(['focus', 'minimize', 'pin', 'close'])('selecting %s runs that action on the right-clicked window only', async (action) => {
    await mount();
    const request = await openMenu('Doc A');
    await select(request, action);
    await waitFor(() => expect(actions()).toEqual([{ hwnd: '1', action, processId: null }]));
  });

  it('Process Manager passes the window process id; a window without one does nothing', async () => {
    await mount([win('1', { processName: 'Alpha', title: 'Doc A' }), win('2', { processName: 'Beta', title: 'Doc B', processId: null })]);
    let request = await openMenu('Doc A');
    await select(request, 'process');
    await waitFor(() => expect(actions()).toEqual([{ hwnd: '1', action: 'process', processId: 1001 }]));
    env.ipc.reset();
    request = await openMenu('Doc B');
    await select(request, 'process');
    await settle();
    expect(actions()).toEqual([]);
  });

  it('forged token, wrong source or wrong kind is ignored and the token is single use', async () => {
    await mount();
    const request = await openMenu();
    await select(request, 'close', { token: 'forged' });
    await select(request, 'close', { source: 'top-bar' });
    await select(request, 'close', { kind: 'launcher' });
    await settle();
    expect(actions()).toEqual([]);
    await select(request, 'close');
    await waitFor(() => expect(actions()).toHaveLength(1));
    await select(request, 'close');
    await settle();
    expect(actions()).toHaveLength(1);
  });

  it('opening a second menu invalidates the first one', async () => {
    await mount();
    const first = await openMenu('Doc A');
    const second = await openMenu('Doc B');
    expect(second.token).not.toBe(first.token);
    await select(first, 'close');
    await settle();
    expect(actions()).toEqual([]);
    await select(second, 'close');
    await waitFor(() => expect(actions()).toEqual([{ hwnd: '2', action: 'close', processId: null }]));
  });

  it('an unknown action is ignored', async () => {
    await mount();
    const request = await openMenu();
    await select(request, 'format-disk');
    await settle();
    expect(actions()).toEqual([]);
  });

  it('a failing overlay request leaves nothing selectable', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    env.ipc.on('show_context_menu_overlay', () => { throw new Error('overlay missing'); });
    const request = await (async () => {
      await fireEvent.contextMenu(tile('Doc A'));
      await waitFor(() => expect(count('show_context_menu_overlay')).toBe(1));
      return env.ipc.argsOf('show_context_menu_overlay')[0].request as Record<string, any>;
    })();
    await settle();
    await select(request, 'close');
    await settle();
    expect(actions()).toEqual([]);
    errors.mockRestore();
  });
});

describe('group reorder drag', () => {
  beforeEach(() => { restoreRects = stubSiblingRects(); });
  const down = (target: Element, x: number) => fireEvent(target, pointerEvent('pointerdown', { x }));
  const move = (target: Element, x: number) => fireEvent(target, pointerEvent('pointermove', { x }));
  const up = (target: Element, x: number) => fireEvent(target, pointerEvent('pointerup', { x }));

  it('dragging a tile past its neighbour reorders the groups and does not activate the window', async () => {
    await mount();
    expect(visualOrder()).toEqual(['Alpha', 'Beta']);
    const a = tile('Doc A');
    await down(a, 10);
    await move(a, 14);
    await move(a, 60);
    await up(a, 60);
    await waitFor(() => expect(visualOrder()).toEqual(['Beta', 'Alpha']));
    expect(count('activate_task_window')).toBe(0);
    await fireEvent.click(a, { detail: 1 });
    await settle();
    expect(count('activate_task_window')).toBe(0);
  });

  it('the new order survives a fresh snapshot of the same windows', async () => {
    await mount();
    const a = tile('Doc A');
    await down(a, 10);
    await move(a, 60);
    await up(a, 60);
    await waitFor(() => expect(visualOrder()).toEqual(['Beta', 'Alpha']));
    await env.snapshot([win('1', { processName: 'Alpha', title: 'Doc A' }), win('2', { processName: 'Beta', title: 'Doc B' })]);
    await settle();
    expect(visualOrder()).toEqual(['Beta', 'Alpha']);
  });

  it('a drag below the threshold is a normal click', async () => {
    await mount();
    const a = tile('Doc A');
    await down(a, 10);
    await move(a, 12);
    await up(a, 12);
    await waitFor(() => expect(count('activate_task_window')).toBe(1));
    expect(visualOrder()).toEqual(['Alpha', 'Beta']);
  });

  it('Escape cancels a drag and restores the original order', async () => {
    await mount();
    const a = tile('Doc A');
    await down(a, 10);
    await move(a, 70);
    await fireEvent.keyDown(window, { key: 'Escape' });
    await up(a, 70);
    await settle();
    expect(visualOrder()).toEqual(['Alpha', 'Beta']);
    expect(count('activate_task_window')).toBe(0);
  });

  it('a secondary-button press never starts a drag or activation', async () => {
    await mount();
    const a = tile('Doc A');
    await fireEvent(a, pointerEvent('pointerdown', { x: 10, button: 2 }));
    await move(a, 70);
    await up(a, 70);
    await settle();
    expect(visualOrder()).toEqual(['Alpha', 'Beta']);
    expect(count('activate_task_window')).toBe(0);
  });

  it('starting to drag hides a hover preview', async () => {
    await mount();
    const a = tile('Doc A');
    await down(a, 10);
    await move(a, 40);
    await waitFor(() => expect(count('hide_task_window_preview')).toBeGreaterThan(0));
  });
});

describe('keyboard and overflow', () => {
  it('arrow keys, Home and End move focus across the window buttons', async () => {
    await mount([win('1', { processName: 'Alpha', title: 'Doc A' }), win('2', { processName: 'Beta', title: 'Doc B' }), win('3', { processName: 'Gamma', title: 'Doc C' })]);
    const strip = screen.getByRole('toolbar', { name: 'Open windows' });
    tile('Doc A').focus();
    await fireEvent.keyDown(strip, { key: 'ArrowRight' });
    expect(document.activeElement).toBe(tile('Doc B'));
    await fireEvent.keyDown(strip, { key: 'End' });
    expect(document.activeElement).toBe(tile('Doc C'));
    await fireEvent.keyDown(strip, { key: 'ArrowLeft' });
    expect(document.activeElement).toBe(tile('Doc B'));
    await fireEvent.keyDown(strip, { key: 'Home' });
    expect(document.activeElement).toBe(tile('Doc A'));
    await fireEvent.keyDown(strip, { key: 'ArrowLeft' });
    expect(document.activeElement).toBe(tile('Doc A'));
  });

  it('announces how many groups are visible and when the strip overflows', async () => {
    await mount();
    expect(screen.getByRole('status').textContent).toBe('2 task groups visible');
    const client = vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(100);
    const scroll = vi.spyOn(HTMLElement.prototype, 'scrollWidth', 'get').mockReturnValue(400);
    await env.snapshot([win('1', { processName: 'Alpha' }), win('2', { processName: 'Beta' }), win('3', { processName: 'Gamma' })]);
    await waitFor(() => expect(screen.getByRole('status').textContent).toBe('3 task groups, use arrow keys to move through hidden items'));
    client.mockRestore();
    scroll.mockRestore();
  });
});
