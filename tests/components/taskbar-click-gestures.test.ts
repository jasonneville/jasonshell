import { fireEvent, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { win, type BottomBarEnv } from '../support/bottomBarHarness';
import { count, mountBar, pointer, pressRelease, settle, tile } from '../support/taskbarUxHarness';

// C6 (middle / shift click) and section 6 (single Tab stop, aria-label, keyboard context menu) of
// docs/audits/2026-12-04-taskbar-hover-click-ux-audit.md. Mocked IPC only.
let env: BottomBarEnv;

const launches = () => env.ipc.argsOf('launch_task_window_instance' as never);
// bottom-bar is granted run_task_window_action, not close_task_window (task-preview only): a middle-click close goes through the
// same request the context menu's Close uses.
const closes = () => env.ipc.argsOf('run_task_window_action').map((args) => args.request as Record<string, unknown>).filter((request) => request.action === 'close');
const previewOnlyCloses = () => env.ipc.argsOf('close_task_window');

/** The sequence WebView2 produces for a middle click: pointerdown, mousedown, pointerup, mouseup, auxclick. */
async function middleClick(target: Element) {
  const down = await fireEvent(target, pointer('pointerdown', { button: 1 }));
  const mouseDown = await fireEvent.mouseDown(target, { button: 1 });
  await fireEvent(target, pointer('pointerup', { button: 1 }));
  await fireEvent.mouseUp(target, { button: 1 });
  await fireEvent(target, new MouseEvent('auxclick', { bubbles: true, cancelable: true, button: 1 }));
  return { pointerDownAllowed: down, mouseDownAllowed: mouseDown };
}

describe('C6 middle and shift click', () => {
  beforeEach(async () => {
    env = await mountBar([
      win('1', { processName: 'Alpha', title: 'Doc A' }),
      win('2', { processName: 'Beta', title: 'Doc B' }),
      win('3', { processName: 'Editor', title: 'a.txt' }),
      win('4', { processName: 'Editor', title: 'b.txt', isActive: true }),
      win('5', { processName: 'Plain', title: 'p1.txt' }),
      win('6', { processName: 'Plain', title: 'p2.txt' })
    ]);
  });

  it('middle-click on a direct tile closes that window through run_task_window_action (never close_task_window)', async () => {
    await middleClick(tile('Doc A'));
    await waitFor(() => expect(closes()).toEqual([{ hwnd: '1', action: 'close', processId: null }]));
    await settle(30);
    expect(closes()).toHaveLength(1);
    expect(previewOnlyCloses()).toHaveLength(0);
    expect(count(env, 'activate_task_window')).toBe(0);
    expect(launches()).toHaveLength(0);
  });

  it('middle-button press is cancelled so the browser never starts autoscroll', async () => {
    const result = await middleClick(tile('Doc A'));
    // At least one of the press events must be default-prevented; either one stops autoscroll.
    expect(result.pointerDownAllowed && result.mouseDownAllowed).toBe(false);
  });

  it("middle-click on a capsule launches a new instance from the group's active member and does not open the gallery", async () => {
    await middleClick(tile(/^Editor/));
    await waitFor(() => expect(launches()).toEqual([{ hwnd: '4' }]));
    await settle(30);
    expect(launches()).toHaveLength(1);
    expect(count(env, 'show_task_gallery')).toBe(0);
    expect(closes()).toHaveLength(0);
  });

  it('middle-click on a capsule with no active member uses the first member', async () => {
    await middleClick(tile(/^Plain/));
    await waitFor(() => expect(launches()).toEqual([{ hwnd: '5' }]));
    expect(closes()).toHaveLength(0);
  });

  it('shift-click on a direct tile launches a new instance of that window and does not activate', async () => {
    await pressRelease(tile('Doc A'), { shiftKey: true });
    await waitFor(() => expect(launches()).toEqual([{ hwnd: '1' }]));
    await settle(30);
    expect(launches()).toHaveLength(1);
    expect(count(env, 'activate_task_window')).toBe(0);
    expect(closes()).toHaveLength(0);
  });

  it('shift-click on a capsule behaves like middle-click on it and does not toggle the gallery', async () => {
    await pressRelease(tile(/^Editor/), { shiftKey: true });
    await waitFor(() => expect(launches()).toEqual([{ hwnd: '4' }]));
    await settle(30);
    expect(launches()).toHaveLength(1);
    expect(count(env, 'show_task_gallery')).toBe(0);
  });

  // The command may not be registered in the typed IPC inventory yet; an unregistered command already rejects in the mock.
  const rejectLaunch = () => { try { env.ipc.on('launch_task_window_instance' as never, (() => { throw new Error('denied'); }) as never); } catch { /* unregistered: rejects by itself */ } };

  it.each([
    ['shift-click on a tile', () => pressRelease(tile('Doc A'), { shiftKey: true })],
    ['middle-click on a capsule', () => middleClick(tile(/^Plain/))],
    ['shift-click on a capsule', () => pressRelease(tile(/^Plain/), { shiftKey: true })]
  ] as const)('a rejected launch (%s) neither throws nor falls back to activation or the gallery', async (_name, gesture) => {
    const unhandled: unknown[] = [];
    const onRejection = (event: PromiseRejectionEvent) => { unhandled.push(event.reason); event.preventDefault(); };
    window.addEventListener('unhandledrejection', onRejection);
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    const warns = vi.spyOn(console, 'warn').mockImplementation(() => undefined);
    rejectLaunch();
    await gesture();
    await waitFor(() => expect(launches()).toHaveLength(1));
    await settle(60);
    expect(count(env, 'activate_task_window')).toBe(0);
    expect(count(env, 'show_task_gallery')).toBe(0);
    expect(closes()).toHaveLength(0);
    expect(unhandled).toEqual([]);
    window.removeEventListener('unhandledrejection', onRejection);
    errors.mockRestore(); warns.mockRestore();
  });

  it('a plain left click on a tile still only activates', async () => {
    await pressRelease(tile('Doc A'));
    await waitFor(() => expect(count(env, 'activate_task_window')).toBe(1));
    await settle(30);
    expect(launches()).toHaveLength(0);
    expect(closes()).toHaveLength(0);
  });

  it('a secondary button other than middle (right) never closes or launches', async () => {
    await fireEvent(tile('Doc A'), pointer('pointerdown', { button: 2 }));
    await fireEvent(tile('Doc A'), pointer('pointerup', { button: 2 }));
    await fireEvent(tile('Doc A'), new MouseEvent('auxclick', { bubbles: true, cancelable: true, button: 2 }));
    await settle(30);
    expect(launches()).toHaveLength(0);
    expect(closes()).toHaveLength(0);
  });
});

describe('section 6 keyboard and screen reader parity', () => {
  beforeEach(async () => {
    env = await mountBar([
      win('1', { processName: 'Alpha', title: 'Doc A' }),
      win('2', { processName: 'Beta', title: 'Doc B', isActive: true }),
      win('3', { processName: 'Gamma', title: 'Doc C', isMinimized: true, toastCount: 1 }),
      win('4', { processName: 'Editor', title: 'a.txt' }),
      win('5', { processName: 'Editor', title: 'b.txt' })
    ]);
  });

  const buttons = () => Array.from(document.querySelectorAll<HTMLButtonElement>('.task-strip .task-button'));
  const tabbable = () => buttons().filter((button) => button.tabIndex >= 0);

  it('the strip is exactly one Tab stop', async () => {
    expect(buttons()).toHaveLength(4);
    expect(tabbable()).toHaveLength(1);
  });

  it('arrow keys move focus and the tab stop follows the focused tile (roving tabindex)', async () => {
    const strip = document.querySelector<HTMLElement>('.task-strip')!;
    const first = tabbable()[0];
    first.focus();
    await fireEvent.keyDown(strip, { key: 'ArrowRight' });
    const second = document.activeElement as HTMLButtonElement;
    expect(second).not.toBe(first);
    expect(tabbable()).toEqual([second]);
    await fireEvent.keyDown(strip, { key: 'End' });
    expect(tabbable()).toEqual([document.activeElement]);
    expect(document.activeElement).toBe(buttons().at(-1));
    await fireEvent.keyDown(strip, { key: 'Home' });
    expect(tabbable()).toEqual([buttons()[0]]);
  });

  it('the capsule is part of the same roving set', async () => {
    const capsule = tile(/^Editor/);
    capsule.focus();
    expect(tabbable()).toEqual([capsule]);
  });

  it('a tile name carries the full title and its state words', async () => {
    const long = 'A very long document title '.repeat(10).trim();
    await env.snapshot([
      win('1', { processName: 'Alpha', title: long, isActive: true }),
      win('2', { processName: 'Beta', title: 'Doc B', isMinimized: true }),
      win('3', { processName: 'Gamma', title: 'Doc C', attentionState: 'requested' })
    ]);
    await waitFor(() => expect(tile(new RegExp(long.slice(0, 20))).getAttribute('aria-label') ?? '').toContain(long));
    expect(tile(new RegExp(long.slice(0, 20))).getAttribute('aria-label') ?? '').toMatch(/active/);
    expect(tile('Doc B').getAttribute('aria-label') ?? '').toMatch(/^Doc B.*minimized/);
    expect(tile('Doc C').getAttribute('aria-label') ?? '').toMatch(/^Doc C.*needs attention/);
  });

  it('a tile name does not claim a state it does not have', async () => {
    const label = tile('Doc A').getAttribute('aria-label') ?? '';
    expect(label).toMatch(/^Doc A/);
    expect(label).not.toMatch(/active|minimized|needs attention/);
  });

  it('Shift+F10 on a focused tile opens the same task-window context menu as a right click, once', async () => {
    const doc = tile('Doc A');
    doc.focus();
    const allowed = await fireEvent.keyDown(doc, { key: 'F10', shiftKey: true });
    await waitFor(() => expect(count(env, 'show_context_menu_overlay')).toBe(1));
    const request = env.ipc.argsOf('show_context_menu_overlay')[0].request as Record<string, any>;
    expect(request).toMatchObject({ source: 'bottom-bar', kind: 'task-window', isMinimized: false, processId: 1001 });
    expect(Number.isFinite(request.x) && Number.isFinite(request.y)).toBe(true);
    expect(allowed).toBe(false); // the key is consumed, so the browser cannot raise a second native menu
    await settle(30);
    expect(count(env, 'show_context_menu_overlay')).toBe(1);
  });

  it('the ContextMenu key on a focused tile opens the same menu', async () => {
    const doc = tile('Doc A');
    doc.focus();
    await fireEvent.keyDown(doc, { key: 'ContextMenu' });
    await waitFor(() => expect(count(env, 'show_context_menu_overlay')).toBe(1));
    expect(env.ipc.argsOf('show_context_menu_overlay')[0].request).toMatchObject({ kind: 'task-window' });
  });

  it('Shift+F10 on a capsule opens the group menu', async () => {
    const capsule = tile(/^Editor/);
    capsule.focus();
    await fireEvent.keyDown(capsule, { key: 'F10', shiftKey: true });
    await waitFor(() => expect(count(env, 'show_context_menu_overlay')).toBe(1));
    expect(env.ipc.argsOf('show_context_menu_overlay')[0].request).toMatchObject({ kind: 'task-group' });
  });

  it('plain F10 and other keys do not open the menu', async () => {
    const doc = tile('Doc A');
    doc.focus();
    await fireEvent.keyDown(doc, { key: 'F10' });
    await fireEvent.keyDown(doc, { key: 'a', shiftKey: true });
    await settle(40);
    expect(count(env, 'show_context_menu_overlay')).toBe(0);
  });
});
