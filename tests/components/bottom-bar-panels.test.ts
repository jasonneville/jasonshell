import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import BottomBar from '../../src/components/BottomBar.svelte';
import { installBottomBarEnv, launcher, win, type BottomBarEnv, type TaskWindow } from '../support/bottomBarHarness';
import { pointerEvent } from '../support/topBarHarness';

// Panels owned by the bottom bar: task gallery (capsule groups), Quick Launch, Process Manager, bar height resize,
// pinned launchers bookkeeping.
let env: BottomBarEnv;
const EDITOR = [win('1', { processName: 'Editor', title: 'a.txt' }), win('2', { processName: 'Editor', title: 'b.txt', isActive: true }), win('3', { processName: 'Solo', title: 'Only' })];

beforeEach(() => { env = installBottomBarEnv({ windows: EDITOR, launchers: [launcher('Zed'), launcher('Alpha')] }); });

async function mount(options: Parameters<typeof installBottomBarEnv>[0] = undefined) {
  if (options) env = installBottomBarEnv(options);
  render(BottomBar);
  await waitFor(() => expect(env.feed.subscribers('taskbar-windows').map((sub) => sub.label)).toEqual(['bottom-bar']));
  await waitFor(() => expect(env.feed.subscribers('taskbar-launchers').map((sub) => sub.label)).toEqual(['bottom-bar']));
  await waitFor(() => expect(env.commands()).toContain('resize_shell_bar'));
  await new Promise((resolve) => setTimeout(resolve, 20));
  env.ipc.reset();
}
const settle = (ms = 20) => new Promise((resolve) => setTimeout(resolve, ms));
const count = (command: string) => env.ipc.callsOf(command as never).length;
const capsule = () => within(screen.getByRole('group', { name: /^Editor/ })).getByRole('button');
const galleryShows = () => env.ipc.argsOf('show_task_gallery').map((args) => args.args as Record<string, any>);
const galleryHides = () => env.ipc.argsOf('hide_task_gallery').map((args) => args.nonce as string | null);

describe('task gallery', () => {
  it('hovering a group capsule opens the gallery after a dwell, anchored to it with every member window', async () => {
    await mount();
    await fireEvent.mouseEnter(capsule());
    expect(galleryShows()).toHaveLength(0);
    await waitFor(() => expect(galleryShows()).toHaveLength(1));
    const request = galleryShows()[0];
    expect(request).toMatchObject({ groupKey: 'editor', label: 'Editor', focusGallery: false, refreshExisting: false });
    expect(request.windows.map((item: TaskWindow) => item.hwnd)).toEqual(['1', '2']);
    expect(typeof request.nonce).toBe('string');
    expect(typeof request.anchorLeft).toBe('number');
    expect(typeof request.anchorWidth).toBe('number');
    await waitFor(() => expect(capsule().getAttribute('aria-expanded')).toBe('true'));
  });

  it('leaving the capsule closes that exact gallery session after a short delay', async () => {
    await mount();
    await fireEvent.mouseEnter(capsule());
    await waitFor(() => expect(galleryShows()).toHaveLength(1));
    await fireEvent.mouseLeave(capsule());
    await waitFor(() => expect(galleryHides()).toEqual([galleryShows()[0].nonce]));
    expect(capsule().getAttribute('aria-expanded')).toBe('false');
  });

  it('a quick pass over the capsule never opens the gallery', async () => {
    await mount();
    await fireEvent.mouseEnter(capsule());
    await fireEvent.mouseLeave(capsule());
    await settle(400);
    expect(galleryShows()).toHaveLength(0);
  });

  it('a single window group has no gallery', async () => {
    await mount();
    await fireEvent.mouseEnter(screen.getByRole('button', { name: /Only/ }));
    await settle(400);
    expect(galleryShows()).toHaveLength(0);
  });

  it('a keyboard or assistive click toggles the gallery with focus requested; the next click closes it', async () => {
    await mount();
    await fireEvent.click(capsule(), { detail: 0 });
    await waitFor(() => expect(galleryShows()).toHaveLength(1));
    expect(galleryShows()[0].focusGallery).toBe(true);
    await fireEvent.click(capsule(), { detail: 0 });
    await waitFor(() => expect(galleryHides()).toEqual([galleryShows()[0].nonce]));
  });

  it('a pointer press-release opens the gallery on release and swallows the click that follows', async () => {
    await mount();
    await fireEvent(capsule(), pointerEvent('pointerdown', { x: 10 }));
    await fireEvent(capsule(), pointerEvent('pointerup', { x: 10 }));
    await waitFor(() => expect(galleryShows()).toHaveLength(1));
    expect(galleryShows()[0].focusGallery).toBe(true);
    await fireEvent.click(capsule(), { detail: 1 });
    await settle();
    expect(galleryShows()).toHaveLength(1);
    expect(galleryHides()).toHaveLength(0);
    // A second press-release toggles it closed.
    await fireEvent(capsule(), pointerEvent('pointerdown', { x: 10 }));
    await fireEvent(capsule(), pointerEvent('pointerup', { x: 10 }));
    await waitFor(() => expect(galleryHides()).toHaveLength(1));
  });

  it('the native closed event for the open nonce collapses the control; other nonces are ignored; a null nonce closes', async () => {
    await mount();
    await fireEvent.click(capsule(), { detail: 0 });
    await waitFor(() => expect(galleryShows()).toHaveLength(1));
    const nonce = galleryShows()[0].nonce;
    await env.events.emit('task-gallery:closed', { nonce: 'some-other-session' });
    await settle();
    expect(capsule().getAttribute('aria-expanded')).toBe('true');
    await env.events.emit('task-gallery:closed', { nonce });
    await waitFor(() => expect(capsule().getAttribute('aria-expanded')).toBe('false'));
    expect(galleryHides()).toHaveLength(0);
    await fireEvent.click(capsule(), { detail: 0 });
    await waitFor(() => expect(galleryShows()).toHaveLength(2));
    expect(galleryShows()[1].nonce).not.toBe(nonce);
    await env.events.emit('task-gallery:closed', { nonce: null });
    await waitFor(() => expect(capsule().getAttribute('aria-expanded')).toBe('false'));
  });

  it('a snapshot while open refreshes the same session with the new member list', async () => {
    vi.stubGlobal('CSS', { escape: (value: string) => value }); // jsdom has no CSS.escape (WebView2 does)
    await mount();
    await fireEvent.click(capsule(), { detail: 0 });
    await waitFor(() => expect(galleryShows()).toHaveLength(1));
    const nonce = galleryShows()[0].nonce;
    await env.snapshot([...EDITOR.slice(0, 2), win('4', { processName: 'Editor', title: 'd.txt' }), EDITOR[2]]);
    await waitFor(() => expect(galleryShows()).toHaveLength(2));
    expect(galleryShows()[1]).toMatchObject({ nonce, refreshExisting: true, focusGallery: false });
    expect(galleryShows()[1].windows.map((item: TaskWindow) => item.hwnd)).toEqual(['1', '2', '4']);
  });

  it('when the group shrinks below two windows the gallery is closed', async () => {
    await mount();
    await fireEvent.click(capsule(), { detail: 0 });
    await waitFor(() => expect(galleryShows()).toHaveLength(1));
    await env.snapshot([EDITOR[0], EDITOR[2]]);
    await waitFor(() => expect(galleryHides()).toEqual([galleryShows()[0].nonce]));
  });

  it('Escape closes the gallery', async () => {
    await mount();
    await fireEvent.click(capsule(), { detail: 0 });
    await waitFor(() => expect(galleryShows()).toHaveLength(1));
    await fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(galleryHides()).toEqual([galleryShows()[0].nonce]));
  });

  it('opening another group first closes the previous session; sessions never share a nonce', async () => {
    await mount({ windows: [...EDITOR, win('5', { processName: 'Term', title: 't1' }), win('6', { processName: 'Term', title: 't2' })] });
    await fireEvent.click(capsule(), { detail: 0 });
    await waitFor(() => expect(galleryShows()).toHaveLength(1));
    const term = within(screen.getByRole('group', { name: /^Term/ })).getByRole('button');
    await fireEvent.click(term, { detail: 0 });
    await waitFor(() => expect(galleryShows()).toHaveLength(2));
    expect(galleryHides()).toEqual([galleryShows()[0].nonce]);
    expect(galleryShows()[1].nonce).not.toBe(galleryShows()[0].nonce);
    expect(galleryShows()[1].groupKey).toBe('term');
  });

  it('a native failure to show the gallery leaves the control collapsed', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    env.ipc.on('show_task_gallery', () => { throw new Error('no window'); });
    await fireEvent.click(capsule(), { detail: 0 });
    await waitFor(() => expect(galleryShows()).toHaveLength(1));
    await waitFor(() => expect(capsule().getAttribute('aria-expanded')).toBe('false'));
    errors.mockRestore();
  });

  it('opening the group context menu first closes an open gallery', async () => {
    await mount();
    await fireEvent.click(capsule(), { detail: 0 });
    await waitFor(() => expect(galleryShows()).toHaveLength(1));
    await fireEvent.contextMenu(capsule(), { clientX: 5, clientY: 5 });
    await waitFor(() => expect(count('show_context_menu_overlay')).toBe(1));
    expect(galleryHides()).toEqual([galleryShows()[0].nonce]);
  });
});

describe('Quick Launch', () => {
  const button = () => screen.getByRole('button', { name: 'Quick Launch' });
  const shows = () => env.ipc.argsOf('show_quick_launch_panel').map((args) => args.args as { anchorLeft: number; anchorWidth: number; nonce: string; rows: Array<{ name: string }> });

  it('opens the panel with the pinned shortcuts sorted by name, anchored to the button', async () => {
    await mount();
    await fireEvent.click(button());
    await waitFor(() => expect(shows()).toHaveLength(1));
    expect(shows()[0].rows.map((row) => row.name)).toEqual(['Alpha', 'Zed']);
    expect(typeof shows()[0].anchorLeft).toBe('number');
    expect(typeof shows()[0].anchorWidth).toBe('number');
    expect(shows()[0].nonce.length).toBeGreaterThan(0);
    expect(button().getAttribute('aria-expanded')).toBe('true');
  });

  it('a click while open hides the panel again', async () => {
    await mount();
    await fireEvent.click(button());
    await waitFor(() => expect(button().getAttribute('aria-expanded')).toBe('true'));
    await fireEvent.click(button());
    await waitFor(() => expect(count('hide_quick_launch_panel')).toBe(1));
    expect(shows()).toHaveLength(1);
  });

  it('a pointer press while open closes the panel and the click that follows does not reopen it', async () => {
    await mount();
    await fireEvent.click(button());
    await waitFor(() => expect(button().getAttribute('aria-expanded')).toBe('true'));
    await fireEvent(button(), pointerEvent('pointerdown', { button: 0 }));
    await waitFor(() => expect(count('hide_quick_launch_panel')).toBe(1));
    await fireEvent.click(button(), { detail: 1 });
    await settle();
    expect(shows()).toHaveLength(1);
  });

  it('the closed event for the current nonce collapses the control; other or malformed events do not', async () => {
    await mount();
    await fireEvent.click(button());
    await waitFor(() => expect(shows()).toHaveLength(1));
    await env.events.emit('quick-launch-panel:closed', { nonce: 'stale' });
    await env.events.emit('quick-launch-panel:closed', null);
    await env.events.emit('quick-launch-panel:closed', { nonce: 5 });
    await settle();
    expect(button().getAttribute('aria-expanded')).toBe('true');
    await env.events.emit('quick-launch-panel:closed', { nonce: shows()[0].nonce });
    await waitFor(() => expect(button().getAttribute('aria-expanded')).toBe('false'));
  });

  it('Escape closes the panel', async () => {
    await mount();
    await fireEvent.click(button());
    await waitFor(() => expect(button().getAttribute('aria-expanded')).toBe('true'));
    await fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(count('hide_quick_launch_panel')).toBe(1));
  });

  it('a second click while the open request is still in flight does not issue another show', async () => {
    await mount();
    let release!: () => void;
    env.ipc.on('show_quick_launch_panel', () => new Promise<void>((resolve) => { release = resolve; }) as never);
    await fireEvent.click(button());
    await waitFor(() => expect(shows()).toHaveLength(1));
    await fireEvent.click(button(), { detail: 1 });
    await settle();
    expect(shows()).toHaveLength(1);
    release();
  });

  it('a failed open is shown, collapses the control, leaves no unhandled rejection and clears on retry', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    env.ipc.on('show_quick_launch_panel', () => { throw new Error('window missing'); });
    await fireEvent.click(button());
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('Quick Launch could not open'));
    expect(button().getAttribute('aria-expanded')).toBe('false');
    expect(errors).toHaveBeenCalledTimes(1);
    env.ipc.on('show_quick_launch_panel', () => undefined);
    await fireEvent.click(button());
    await waitFor(() => expect(button().getAttribute('aria-expanded')).toBe('true'));
    expect(screen.queryByRole('alert')).toBeNull();
    errors.mockRestore();
  });

  it('a failed close is shown and the control stays open', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    await fireEvent.click(button());
    await waitFor(() => expect(button().getAttribute('aria-expanded')).toBe('true'));
    env.ipc.on('hide_quick_launch_panel', () => { throw new Error('busy'); });
    await fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(screen.getByRole('alert').textContent).toBe('Quick Launch could not close'));
    expect(button().getAttribute('aria-expanded')).toBe('true');
    errors.mockRestore();
  });

  it('reopening after a close uses a new session nonce', async () => {
    await mount();
    await fireEvent.click(button());
    await waitFor(() => expect(shows()).toHaveLength(1));
    await env.events.emit('quick-launch-panel:closed', { nonce: shows()[0].nonce });
    await waitFor(() => expect(button().getAttribute('aria-expanded')).toBe('false'));
    await fireEvent.click(button());
    await waitFor(() => expect(shows()).toHaveLength(2));
    expect(shows()[1].nonce).not.toBe(shows()[0].nonce);
  });

  it('a launcher change published on the feed is what the next open shows', async () => {
    await mount();
    env.launchers = [launcher('Mid')];
    await settle();
    await fireEvent.click(button());
    await waitFor(() => expect(shows()).toHaveLength(1));
    expect(shows()[0].rows.map((row) => row.name)).toEqual(['Mid']);
    expect(env.commands()).not.toContain('list_pinned_taskbar_apps');
  });

  it('a failing shortcut load yields an empty list rather than breaking the bar', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    env = installBottomBarEnv({ windows: EDITOR });
    env.feed.fail('taskbar-launchers', 'failed');
    render(BottomBar);
    await waitFor(() => expect(env.feed.subscribers('taskbar-launchers').map((sub) => sub.label)).toEqual(['bottom-bar']));
    await settle();
    await fireEvent.click(button());
    await waitFor(() => expect(shows()).toHaveLength(1));
    expect(shows()[0].rows).toEqual([]);
    errors.mockRestore();
  });

  it('remembers the pinned shortcut order across loads', async () => {
    env = installBottomBarEnv({ windows: [], launchers: [launcher('A'), launcher('B'), launcher('C')] });
    // Rust holds the saved order; the renderer reconciles it with the live launchers and writes it back.
    env.uiState.seed('launcherOrder', ['C:\\Taskbar\\B.lnk', 'C:\\Taskbar\\A.lnk']);
    render(BottomBar);
    await waitFor(() => expect(env.feed.subscribers('taskbar-launchers').map((sub) => sub.label)).toEqual(['bottom-bar']));
    await waitFor(() => expect(env.uiState.value('launcherOrder')).toEqual(['C:\\Taskbar\\B.lnk', 'C:\\Taskbar\\A.lnk', 'C:\\Taskbar\\C.lnk']));
  });
});

describe('Process Manager launcher moved to the top bar', () => {
  const shows = () => env.ipc.argsOf('show_process_manager');

  it('the bottom bar renders no Process Manager button but keeps Quick Launch and the task strip', async () => {
    await mount();
    expect(screen.queryByRole('button', { name: 'Open process manager' })).toBeNull();
    expect(document.querySelector('.process-manager-button')).toBeNull();
    expect(screen.getByRole('toolbar', { name: 'Open windows' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Quick Launch' })).toBeTruthy();
  });

  it('the native open request is no longer handled by the bottom bar', async () => {
    await mount();
    expect(env.events.listenerCount('process-manager:open-requested')).toBe(0);
    await env.events.emit('process-manager:open-requested');
    await settle();
    expect(shows()).toHaveLength(0);
  });
});

describe('bar height resize handle', () => {
  const handle = () => screen.getByRole('button', { name: 'Resize bottom bar' });
  const resizes = () => env.ipc.argsOf('resize_shell_bar').map((args) => args.request as { edge: string; heightLogical: number });
  const saves = () => env.ipc.argsOf('save_shell_bar_height').map((args) => args.request as { edge: string; heightLogical: number });
  const frame = () => new Promise((resolve) => requestAnimationFrame(() => setTimeout(resolve, 0)));
  afterEach(() => undefined);

  it('is absent while locked and the persisted height is applied to the native bar on load', async () => {
    env = installBottomBarEnv({ windows: [] });
    render(BottomBar);
    await waitFor(() => expect(resizes()[0]).toEqual({ edge: 'bottom', heightLogical: 32.4 }));
    expect(screen.queryByRole('button', { name: 'Resize bottom bar' })).toBeNull();
  });

  it('dragging up grows the bar frame by frame and saves the final height once on release', async () => {
    await mount({ windows: [], lockHeight: false });
    await fireEvent(handle(), pointerEvent('pointerdown', { y: 100, button: 0 }));
    await fireEvent(handle(), pointerEvent('pointermove', { y: 90 }));
    await frame();
    await waitFor(() => expect(resizes().map((request) => request.heightLogical)).toContain(42.4));
    expect(saves()).toHaveLength(0);
    await fireEvent(handle(), pointerEvent('pointermove', { y: 80 }));
    await fireEvent(handle(), pointerEvent('pointerup', { y: 80 }));
    await waitFor(() => expect(saves()).toEqual([{ edge: 'bottom', heightLogical: 52.4 }]));
  });

  it('clamps to the minimum and maximum and ignores non-primary buttons', async () => {
    await mount({ windows: [], lockHeight: false });
    await fireEvent(handle(), pointerEvent('pointerdown', { y: 100, button: 2 }));
    await fireEvent(handle(), pointerEvent('pointermove', { y: -900 }));
    await fireEvent(handle(), pointerEvent('pointerup', { y: -900 }));
    await settle();
    expect(saves()).toHaveLength(0);
    await fireEvent(handle(), pointerEvent('pointerdown', { y: 100, button: 0 }));
    await fireEvent(handle(), pointerEvent('pointermove', { y: -900 }));
    await fireEvent(handle(), pointerEvent('pointerup', { y: -900 }));
    await waitFor(() => expect(saves().at(-1)).toEqual({ edge: 'bottom', heightLogical: 120 }));
    await fireEvent(handle(), pointerEvent('pointerdown', { y: 100, button: 0 }));
    await fireEvent(handle(), pointerEvent('pointermove', { y: 900 }));
    await fireEvent(handle(), pointerEvent('pointerup', { y: 900 }));
    await waitFor(() => expect(saves().at(-1)).toEqual({ edge: 'bottom', heightLogical: 24 }));
  });
});

// Menu-open latency (fix #2): hovering or focusing Quick Launch warms its lazy window; it never opens anything and
// never fires while the panel is marked open.
describe('Quick Launch prewarm on hover and focus', () => {
  const button = () => screen.getByRole('button', { name: 'Quick Launch' });
  const prewarms = () => env.ipc.argsOf('prewarm_panel' as never).map((args) => {
    const record = args as { panel?: string; request?: { panel?: string } };
    return record.panel ?? record.request?.panel;
  });
  const enter = () => button().dispatchEvent(new MouseEvent('pointerenter', { bubbles: true }));
  const idle = () => env.ipc.on('prewarm_panel' as never, (() => undefined) as never);

  it('pointer enter warms the quick launch window and shows nothing', async () => {
    await mount();
    idle();
    enter();
    await waitFor(() => expect(prewarms()).toEqual(['quickLaunch']));
    expect(count('show_quick_launch_panel')).toBe(0);
  });

  it('keyboard focus warms it as well', async () => {
    await mount();
    idle();
    button().focus();
    await waitFor(() => expect(prewarms()).toEqual(['quickLaunch']));
    expect(count('show_quick_launch_panel')).toBe(0);
  });

  it('enter plus focus while a prewarm is in flight issue one request', async () => {
    await mount();
    let release!: () => void;
    env.ipc.on('prewarm_panel' as never, (() => new Promise<void>((resolve) => { release = resolve; })) as never);
    enter();
    await waitFor(() => expect(prewarms()).toHaveLength(1));
    enter();
    button().focus();
    await settle(40);
    expect(prewarms()).toHaveLength(1);
    release();
  });

  it('no prewarm while the panel is marked open', async () => {
    await mount();
    idle();
    await fireEvent.click(button());
    await waitFor(() => expect(button().getAttribute('aria-expanded')).toBe('true'));
    env.ipc.reset();
    idle();
    enter();
    button().focus();
    await settle(60);
    expect(prewarms()).toEqual([]);
  });

  it('a failing prewarm is swallowed: no error is logged and the click still opens the panel', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    env.ipc.on('prewarm_panel' as never, (() => { throw new Error('exiting'); }) as never);
    enter();
    await waitFor(() => expect(prewarms()).toHaveLength(1));
    await settle(20);
    expect(errors).not.toHaveBeenCalled();
    expect(screen.queryByRole('alert')).toBeNull();
    await fireEvent.click(button());
    await waitFor(() => expect(button().getAttribute('aria-expanded')).toBe('true'));
    errors.mockRestore();
  });
});
