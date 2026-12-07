import { fireEvent, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { win, type BottomBarEnv } from '../support/bottomBarHarness';
import { count, deferred, type Deferred, groupLabels, mountBar, pressRelease, settle, tile } from '../support/taskbarUxHarness';

// C1/C2/C5 of docs/audits/2026-12-04-taskbar-hover-click-ux-audit.md: a tile click changes the tile in the same frame,
// never waits on the preview hide, never disables the tile, never drops a second click, and a stale suppression flag
// never swallows a later keyboard activation. Mocked IPC only.
let env: BottomBarEnv;
const SHORT = { timeout: 300 };

beforeEach(async () => {
  env = await mountBar([
    win('1', { processName: 'Alpha', title: 'Doc A' }),
    win('2', { processName: 'Beta', title: 'Doc B', isActive: true }),
    win('3', { processName: 'Gamma', title: 'Doc C', isMinimized: true })
  ]);
});

// The activation lane (latestInvoke) is module state shared by every test: never leave a call hanging.
const openHolds: Array<Deferred> = [];
afterEach(async () => { for (const hold of openHolds.splice(0)) hold.resolve(); await settle(10); });

/** Hold every activate_task_window open until the test releases it; returns the releases in call order. */
function holdActivations() {
  const holds: Array<Deferred> = [];
  env.ipc.on('activate_task_window', () => { const hold = deferred(); holds.push(hold); openHolds.push(hold); return hold.promise as never; });
  return holds;
}

describe('C1 optimistic activation', () => {
  it('an inactive tile is shown active, and the old active tile inactive, before activation resolves', async () => {
    holdActivations();
    await fireEvent.click(tile('Doc A'));
    await waitFor(() => expect(groupLabels()).toEqual(['Alpha, 1 window, active', 'Beta, 1 window', 'Gamma, 1 window, minimized']), SHORT);
  });

  it('a minimized tile is shown restored (active, not minimized) before activation resolves', async () => {
    holdActivations();
    await fireEvent.click(tile('Doc C'));
    await waitFor(() => expect(groupLabels()).toContain('Gamma, 1 window, active'), SHORT);
    expect(groupLabels()).not.toContain('Gamma, 1 window, active, minimized');
  });

  it('clicking the active tile shows it minimized before activation resolves', async () => {
    holdActivations();
    await fireEvent.click(tile('Doc B'));
    await waitFor(() => expect(groupLabels()).toContain('Beta, 1 window, minimized'), SHORT);
  });

  it('the pointer press-release path is optimistic too', async () => {
    holdActivations();
    await pressRelease(tile('Doc A'));
    await waitFor(() => expect(groupLabels()).toContain('Alpha, 1 window, active'), SHORT);
  });

  it('activation starts without waiting for the preview hide', async () => {
    env.ipc.on('hide_task_window_preview', () => new Promise(() => undefined) as never);
    env.ipc.on('allocate_task_preview_request_id', () => new Promise(() => undefined) as never);
    await fireEvent.click(tile('Doc A'));
    await waitFor(() => expect(env.ipc.argsOf('activate_task_window')).toEqual([{ hwnd: '1', minimizeIfActive: false }]), SHORT);
  });

  it('the click path never allocates a preview request id and hides unconditionally (no requestId)', async () => {
    await fireEvent.click(tile('Doc A'));
    await waitFor(() => expect(count(env, 'activate_task_window')).toBe(1));
    await settle(50);
    expect(count(env, 'allocate_task_preview_request_id')).toBe(0);
    for (const args of env.ipc.argsOf('hide_task_window_preview')) expect(args.requestId).toBeUndefined();
  });

  it('a successful activation still asks Rust to republish the real window list', async () => {
    await fireEvent.click(tile('Doc A'));
    await waitFor(() => expect(count(env, 'request_taskbar_windows_refresh')).toBe(1));
  });

  it('a failed activation shows the optimistic state first, then requests a refresh to roll it back', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    const hold = deferred();
    openHolds.push(hold);
    env.ipc.on('activate_task_window', () => hold.promise as never);
    await fireEvent.click(tile('Doc A'));
    await waitFor(() => expect(groupLabels()).toContain('Alpha, 1 window, active'), SHORT);
    expect(count(env, 'request_taskbar_windows_refresh')).toBe(0);
    hold.reject(new Error('denied'));
    await waitFor(() => expect(count(env, 'request_taskbar_windows_refresh')).toBe(1));
    // Rust republishes the truth; the strip follows it.
    await env.snapshot([win('1', { processName: 'Alpha', title: 'Doc A' }), win('2', { processName: 'Beta', title: 'Doc B', isActive: true }), win('3', { processName: 'Gamma', title: 'Doc C', isMinimized: true })]);
    await waitFor(() => expect(groupLabels()).toContain('Beta, 1 window, active'));
    errors.mockRestore();
  });
});

describe('C2 no disabled tile, no dropped click', () => {
  it('the tile is never disabled while its activation is in flight (aria-busy is allowed)', async () => {
    holdActivations();
    const doc = tile('Doc A');
    await fireEvent.click(doc);
    await waitFor(() => expect(count(env, 'activate_task_window')).toBe(1));
    expect(doc.hasAttribute('disabled')).toBe(false);
    expect((doc as HTMLButtonElement).disabled).toBe(false);
    expect(doc.getAttribute('aria-disabled')).not.toBe('true');
    if (doc.hasAttribute('aria-busy')) expect(doc.getAttribute('aria-busy')).toBe('true');
  });

  it('a second click during an in-flight activation is not dropped: the latest request wins', async () => {
    const holds = holdActivations();
    await fireEvent.click(tile('Doc A'));
    await waitFor(() => expect(holds).toHaveLength(1));
    await fireEvent.click(tile('Doc C'));
    // The strip already shows the newest intent while the first call is still running.
    await waitFor(() => expect(groupLabels()).toEqual(['Alpha, 1 window', 'Beta, 1 window', 'Gamma, 1 window, active']), SHORT);
    holds[0].resolve();
    await waitFor(() => expect(holds).toHaveLength(2));
    expect(env.ipc.argsOf('activate_task_window').at(-1)).toEqual({ hwnd: '3', minimizeIfActive: false });
    holds[1].resolve();
    await waitFor(() => expect(count(env, 'request_taskbar_windows_refresh')).toBeGreaterThan(0));
  });

  it('a pointer press-release on another tile during an in-flight activation is still handled', async () => {
    const holds = holdActivations();
    await pressRelease(tile('Doc A'));
    await waitFor(() => expect(holds).toHaveLength(1));
    await pressRelease(tile('Doc C'));
    await waitFor(() => expect(groupLabels()).toContain('Gamma, 1 window, active'), SHORT);
    holds[0].resolve();
    await waitFor(() => expect(holds).toHaveLength(2));
    expect(env.ipc.argsOf('activate_task_window').at(-1)).toMatchObject({ hwnd: '3' });
    holds[1].resolve();
  });

  it('a rapid double click on one tile reaches Rust as two requests, the last one deciding', async () => {
    const holds = holdActivations();
    await fireEvent.click(tile('Doc A'));
    await waitFor(() => expect(holds).toHaveLength(1));
    await fireEvent.click(tile('Doc A'));
    holds[0].resolve();
    await waitFor(() => expect(holds).toHaveLength(2));
    // The first click made A active locally, so the second click means "minimize".
    expect(env.ipc.argsOf('activate_task_window').at(-1)).toEqual({ hwnd: '1', minimizeIfActive: true });
    holds[1].resolve();
  });
});

describe('C5 click suppression only covers the click of its own pointer gesture', () => {
  it('pointer release activates once and swallows the trailing mouse click (detail > 0)', async () => {
    await pressRelease(tile('Doc A'));
    await waitFor(() => expect(count(env, 'activate_task_window')).toBe(1));
    await settle(50);
    expect(count(env, 'activate_task_window')).toBe(1);
  });

  it('a keyboard Enter (click with detail 0) after a mouse activation on the same tile activates again', async () => {
    // The capture can leave the trailing click unconsumed: no click arrives after the release.
    await pressRelease(tile('Doc A'), { click: false });
    await waitFor(() => expect(count(env, 'activate_task_window')).toBe(1));
    await fireEvent.click(tile('Doc A'), { detail: 0 });
    await waitFor(() => expect(count(env, 'activate_task_window')).toBe(2));
    // The first activation made A active, so the keyboard click minimizes it.
    expect(env.ipc.argsOf('activate_task_window').at(-1)).toEqual({ hwnd: '1', minimizeIfActive: true });
  });

  it('a stale flag does not outlive the next press: a fresh pointer gesture and its click still activate exactly once', async () => {
    await pressRelease(tile('Doc A'), { click: false });
    await waitFor(() => expect(count(env, 'activate_task_window')).toBe(1));
    await pressRelease(tile('Doc A'));
    await waitFor(() => expect(count(env, 'activate_task_window')).toBe(2));
    await settle(50);
    expect(count(env, 'activate_task_window')).toBe(2);
  });
});
