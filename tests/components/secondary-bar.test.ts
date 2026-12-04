import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import BottomBar from '../../src/components/BottomBar.svelte';
import { resolveSurfaceFromLabel, shellSurfaceMetadata } from '../../src/lib/shellSurface';
import { surfaceComponentLoaders } from '../../src/lib/surfaceLoader';
import { installBottomBarEnv, win, type BottomBarEnv, type TaskWindow } from '../support/bottomBarHarness';

// PRD-25 / WIN-23 renderer contract for the secondary-monitor strip (`secondary-bar-<n>`):
//  * `resolveSurfaceFromLabel('secondary-bar-<n>')` -> 'secondary-bar' (grammar ^secondary-bar-[1-9][0-9]{0,5}$ only), with
//    metadata and a surface loader entry; the loader's component mounts BottomBar with `variant="secondary"`.
//  * `BottomBar` accepts `variant?: 'primary' | 'secondary'` (default primary). The secondary variant reads its monitor
//    from `window.__JASONSHELL_MONITOR_KEY__` (injected by Rust at window build) and shows only windows whose
//    `monitorKey` equals it. It is read-only: no launchers, preview, gallery, context menu, process manager, resize
//    controller, quick launch, and never `save_ui_state`; it shows a local, non-interactive `<time>` clock.
//  * Taskbar snapshots carry `monitorKey: string` (empty when the Rust setting is off).
const KEY = '\\\\.\\DISPLAY2';
const OTHER = '\\\\.\\DISPLAY1';
type KeyedWindow = TaskWindow & { monitorKey: string };
const on = (hwnd: string, monitorKey: string, overrides: Partial<TaskWindow> = {}): KeyedWindow => ({ ...win(hwnd, overrides), monitorKey });

/** Commands a secondary strip may ever issue (ACL minimum + optional diagnostics/readiness). */
const ALLOWED_COMMANDS = new Set([
  'subscribe_state', 'ack_state', 'unsubscribe_state', 'activate_task_window', 'run_task_window_action', 'record_diagnostic', 'surface_ready'
]);

let env: BottomBarEnv;
const host = window as unknown as Record<string, unknown>;
beforeEach(() => { host.__JASONSHELL_MONITOR_KEY__ = KEY; });
afterEach(() => { delete host.__JASONSHELL_MONITOR_KEY__; });

async function mountSecondary(windows: KeyedWindow[] = [on('1', KEY, { processName: 'Alpha', title: 'Doc A' }), on('2', OTHER, { processName: 'Beta', title: 'Doc B' })]) {
  env = installBottomBarEnv({ windows });
  render(BottomBar, { props: { variant: 'secondary' } });
  await waitFor(() => expect(env.feed.subscribers('taskbar-windows').length).toBe(1));
  await new Promise((resolve) => setTimeout(resolve, 30));
}
const groupLabels = () => screen.queryAllByRole('group').map((element) => element.getAttribute('aria-label'));
const issued = () => [...new Set(env.commands())];

describe('surface resolution', () => {
  it.each(['secondary-bar-1', 'secondary-bar-6', 'secondary-bar-42', 'secondary-bar-999999'])('%s routes to the secondary-bar surface', (label) => {
    expect(resolveSurfaceFromLabel(label)).toBe('secondary-bar');
  });

  it.each([
    'secondary-bar', 'secondary-bar-', 'secondary-bar-0', 'secondary-bar-01', 'secondary-bar-1000000', 'secondary-bar-1x',
    'secondary-bar--1', 'secondary-bar-1 ', 'Secondary-bar-1', 'secondary-bar-١', 'secondary-bar-1-m0', 'secondary-bar-*'
  ])('%j never boots a surface', (label) => {
    expect(resolveSurfaceFromLabel(label)).toBe('unknown');
  });

  it('does not disturb the existing bar and snip routes', () => {
    expect(resolveSurfaceFromLabel('bottom-bar')).toBe('bottom-bar');
    expect(resolveSurfaceFromLabel('top-bar')).toBe('top-bar');
    expect(resolveSurfaceFromLabel('snip-overlay-7-m0')).toBe('snip-overlay');
    expect(resolveSurfaceFromLabel(undefined)).toBe('unknown');
  });

  it('has metadata and a lazy loader for the surface', () => {
    expect(shellSurfaceMetadata['secondary-bar' as keyof typeof shellSurfaceMetadata]?.title).toBeTruthy();
    expect(typeof (surfaceComponentLoaders as Record<string, unknown>)['secondary-bar']).toBe('function');
  });
});

describe('secondary variant: monitor filtering', () => {
  it('lists only the windows on its own monitor', async () => {
    await mountSecondary();
    expect(groupLabels()).toEqual(['Alpha, 1 window']);
    expect(screen.getByRole('button', { name: /Doc A/ })).toBeTruthy();
    expect(screen.queryByRole('button', { name: /Doc B/ })).toBeNull();
  });

  it('windows with an empty monitorKey (setting off) are never shown', async () => {
    await mountSecondary([on('1', ''), on('2', KEY, { processName: 'Beta', title: 'Doc B' })]);
    expect(groupLabels()).toEqual(['Beta, 1 window']);
  });

  it('shows the empty message when no window lives on this monitor', async () => {
    await mountSecondary([on('2', OTHER)]);
    expect(await screen.findByText('No open task windows')).toBeTruthy();
  });

  it('follows snapshots: a window moved onto this monitor appears, one moved away disappears', async () => {
    await mountSecondary();
    await env.snapshot([on('1', OTHER, { processName: 'Alpha' }), on('2', KEY, { processName: 'Beta', title: 'Doc B' })]);
    await waitFor(() => expect(groupLabels()).toEqual(['Beta, 1 window']));
  });

  it('matches the key exactly (case and prefix sensitive device names)', async () => {
    await mountSecondary([on('1', KEY.toLowerCase(), { processName: 'Lower' }), on('2', `${KEY}1`, { processName: 'Longer' }), on('3', KEY, { processName: 'Exact' })]);
    expect(groupLabels()).toEqual(['Exact, 1 window']);
  });

  it('the primary variant is unchanged: it still lists every window regardless of monitorKey', async () => {
    env = installBottomBarEnv({ windows: [on('1', KEY, { processName: 'Alpha' }), on('2', OTHER, { processName: 'Beta' }), on('3', '', { processName: 'Gamma' })] });
    render(BottomBar);
    await waitFor(() => expect(groupLabels().sort()).toEqual(['Alpha, 1 window', 'Beta, 1 window', 'Gamma, 1 window']));
  });
});

describe('secondary variant: read-only strip', () => {
  it('renders no launchers, quick launch or process manager and subscribes to no launcher topic', async () => {
    await mountSecondary();
    expect(screen.queryByLabelText('Pinned Explorer taskbar apps')).toBeNull();
    expect(screen.queryByRole('button', { name: /quick launch/i })).toBeNull();
    expect(screen.queryByRole('button', { name: /process manager/i })).toBeNull();
    expect(env.feed.subscribers('taskbar-launchers')).toHaveLength(0);
  });

  it('click activates the window through the minimal command and nothing else', async () => {
    await mountSecondary();
    await fireEvent.click(screen.getByRole('button', { name: /Doc A/ }));
    await waitFor(() => expect(env.ipc.argsOf('activate_task_window')).toEqual([{ hwnd: '1', minimizeIfActive: false }]));
    expect(issued().every((command) => ALLOWED_COMMANDS.has(command)), `issued: ${issued().join(', ')}`).toBe(true);
    expect(env.commands()).not.toContain('request_taskbar_windows_refresh');
  });

  it('hover never allocates or shows a preview or gallery', async () => {
    await mountSecondary([on('1', KEY, { processName: 'Alpha', title: 'Doc A' }), on('2', KEY, { processName: 'Alpha', title: 'Doc A2' }), on('3', KEY, { processName: 'Beta', title: 'Doc B' })]);
    for (const name of [/Doc B/, /Alpha/]) {
      const target = screen.getAllByRole('button', { name })[0];
      await fireEvent.mouseEnter(target);
      await fireEvent.focus(target);
    }
    await new Promise((resolve) => setTimeout(resolve, 700));
    for (const forbidden of ['allocate_task_preview_request_id', 'show_task_window_preview', 'show_task_gallery', 'hide_task_window_preview', 'sync_task_gallery_thumbnails']) {
      expect(env.commands(), forbidden).not.toContain(forbidden);
    }
    expect(screen.queryByRole('dialog')).toBeNull();
  });

  it('right-click opens no context menu and issues no command', async () => {
    await mountSecondary();
    const before = env.commands().length;
    await fireEvent.contextMenu(screen.getByRole('button', { name: /Doc A/ }));
    await fireEvent.contextMenu(screen.getByRole('toolbar', { name: 'Open windows' }));
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(env.commands().slice(before)).toEqual([]);
    expect(screen.queryByRole('menu')).toBeNull();
  });

  it('never persists UI state, resizes the bar or saves settings, whatever the user does', async () => {
    await mountSecondary();
    const tile = screen.getByRole('button', { name: /Doc A/ });
    await fireEvent.keyDown(tile, { key: 'ArrowRight' });
    await fireEvent.keyDown(tile, { key: 'ArrowRight', ctrlKey: true });
    await fireEvent.pointerDown(tile, { button: 0, pointerId: 1, clientX: 10, clientY: 10 });
    await fireEvent.pointerMove(tile, { pointerId: 1, clientX: 90, clientY: 12 });
    await fireEvent.pointerUp(tile, { pointerId: 1, clientX: 90, clientY: 12 });
    await new Promise((resolve) => setTimeout(resolve, 50));
    for (const forbidden of ['save_ui_state', 'migrate_ui_state_if_absent', 'resize_shell_bar', 'save_shell_bar_height', 'save_shell_bar_lock', 'save_shell_settings', 'relay_shell_event']) {
      expect(env.commands(), forbidden).not.toContain(forbidden);
    }
    expect(issued().every((command) => ALLOWED_COMMANDS.has(command)), `issued: ${issued().join(', ')}`).toBe(true);
  });

  it('exposes no resize handle and no draggable group', async () => {
    await mountSecondary();
    expect(screen.queryByRole('separator')).toBeNull();
    expect(document.querySelector('[data-bar-resize-handle], .bar-resize-handle, .shell-bar-resize-handle')).toBeNull();
    expect(document.querySelector('[draggable="true"]')).toBeNull();
  });

  it('subscribes to the allowed feed topics only (taskbar-windows, settings, ui-state)', async () => {
    await mountSecondary();
    const topics = new Set(env.feed.subscribeCalls.map((call) => call.topic));
    for (const topic of topics) expect(['taskbar-windows', 'settings', 'ui-state']).toContain(topic);
    expect(topics.has('taskbar-windows')).toBe(true);
  });
});

describe('secondary variant: local clock', () => {
  it('shows the current local time in a non-interactive <time> element', async () => {
    await mountSecondary();
    const clock = document.querySelector('time');
    expect(clock, 'secondary strip must render a <time> clock').toBeTruthy();
    expect(clock!.textContent).toMatch(/\d{1,2}[:.]\d{2}/);
    expect(clock!.closest('button, a')).toBeNull();
    expect(within(document.body).queryByRole('button', { name: /calendar/i })).toBeNull();
  });

  it('clicking the clock issues no command', async () => {
    await mountSecondary();
    const before = env.commands().length;
    await fireEvent.click(document.querySelector('time')!);
    expect(env.commands().length).toBe(before);
  });

  it('the primary bar has no secondary clock', async () => {
    env = installBottomBarEnv({ windows: [] });
    render(BottomBar);
    await waitFor(() => expect(env.feed.subscribers('taskbar-windows')).toHaveLength(1));
    expect(document.querySelector('time')).toBeNull();
  });
});
