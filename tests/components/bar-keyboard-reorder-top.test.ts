import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { installTopBarEnv, pointerEvent, stubSiblingRects, type TopBarEnv } from '../support/topBarHarness';

// VIS-13 (top bar): Alt+Shift+ArrowLeft/ArrowRight moves the focused control or pinned folder one slot, clamped at the
// ends, keeps DOM focus on the moved item, announces it in a polite live region, and persists through the SAME path pointer
// reorder uses: `save_ui_state` section `controlOrder` for controls, `reorder_pinned_stack_folders` for pins.
vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

const PINS = [
  { id: 'a', name: 'Alpha', path: 'C:\\work\\alpha' },
  { id: 'b', name: 'Beta', path: 'C:\\work\\beta' },
  { id: 'c', name: 'Gamma', path: 'C:\\work\\gamma' }
];
const DEFAULT = ['terminal', 'command', 'tray', 'mic', 'processes', 'sound', 'snip'];
let env: TopBarEnv;

beforeEach(() => { env = installTopBarEnv({ pins: PINS }); });
// A held save that a failing assertion never released would block the module-level pin write queue for later tests.
const holds: Array<Array<() => void>> = [];
// Saves hung on purpose (settle only here, by rejecting) for the never-settling-save tests; also restores real timers.
const hung: Array<() => void> = [];
afterEach(() => {
  vi.useRealTimers();
  for (const queue of holds.splice(0)) while (queue.length) queue.shift()!();
  for (const settleHung of hung.splice(0)) settleHung();
});

async function mount() {
  render(TopBar);
  await screen.findByRole('button', { name: 'Open pinned folder Alpha' });
  await waitFor(() => expect(env.feed.subscribers('stack-pins').map((sub) => sub.label)).toEqual(['top-bar']));
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await new Promise((resolve) => setTimeout(resolve, 40));
  env.ipc.reset();
}
const ALT_SHIFT = { altKey: true, shiftKey: true };
/** Dispatches the key on the element; resolves to false when a handler called preventDefault. */
const key = (target: Element, name: string, init: KeyboardEventInit = ALT_SHIFT) => fireEvent.keyDown(target, { key: name, ...init });
const control = (name: string) => screen.getByRole('button', { name });
const pin = (name: string) => screen.getByRole('button', { name: `Open pinned folder ${name}` });
const stored = () => env.uiState.value<string[]>('controlOrder');
const controlSaves = () => env.ipc.argsOf('save_ui_state').filter((args) => (args.request as { section: string }).section === 'controlOrder');
const pinReorders = () => env.ipc.argsOf('reorder_pinned_stack_folders');
const liveText = () => Array.from(document.querySelectorAll('[aria-live="polite"], [role="status"]')).map((node) => node.textContent ?? '').join(' | ');
const settle = () => new Promise((resolve) => setTimeout(resolve, 40));
const itemOrder = () => Array.from(document.querySelectorAll<HTMLElement>('[data-top-bar-control]'))
  .sort((a, b) => Number.parseInt(a.style.order || '0', 10) - Number.parseInt(b.style.order || '0', 10))
  .map((node) => node.dataset.topBarControl);

describe('VIS-13 top-bar controls', () => {
  it('Alt+Shift+ArrowRight moves the focused control one slot, persists controlOrder, keeps focus and announces it', async () => {
    await mount();
    const terminal = control('Open persistent terminal');
    terminal.focus();
    expect(await key(terminal, 'ArrowRight')).toBe(false);
    await waitFor(() => expect(stored()).toEqual(['command', 'terminal', 'tray', 'mic', 'processes', 'sound', 'snip']));
    expect(itemOrder()).toEqual(['command', 'terminal', 'tray', 'mic', 'processes', 'sound', 'snip']);
    expect(document.activeElement).toBe(control('Open persistent terminal'));
    await waitFor(() => expect(liveText()).toMatch(/Terminal moved to position 2 of 7/));
    expect(controlSaves()).toHaveLength(1);
  });

  it('Alt+Shift+ArrowLeft moves one slot earlier and repeated presses keep following the moved control', async () => {
    await mount();
    const sound = control('Open sound controls');
    sound.focus();
    await key(sound, 'ArrowLeft');
    await waitFor(() => expect(stored()).toEqual(['terminal', 'command', 'tray', 'mic', 'sound', 'processes', 'snip']));
    expect(document.activeElement).toBe(control('Open sound controls'));
    await key(document.activeElement as Element, 'ArrowLeft');
    await waitFor(() => expect(stored()).toEqual(['terminal', 'command', 'tray', 'sound', 'mic', 'processes', 'snip']));
    expect(document.activeElement).toBe(control('Open sound controls'));
  });

  it('Alt+Shift+Arrow moves the Process Manager control, persists, keeps focus and announces it', async () => {
    await mount();
    const processes = control('Open process manager');
    processes.focus();
    expect(await key(processes, 'ArrowRight')).toBe(false);
    await waitFor(() => expect(stored()).toEqual(['terminal', 'command', 'tray', 'mic', 'sound', 'processes', 'snip']));
    expect(itemOrder()).toEqual(['terminal', 'command', 'tray', 'mic', 'sound', 'processes', 'snip']);
    expect(document.activeElement).toBe(control('Open process manager'));
    await waitFor(() => expect(liveText()).toMatch(/Process Manager moved to position 6 of 7/));
    await key(document.activeElement as Element, 'ArrowLeft');
    await key(document.activeElement as Element, 'ArrowLeft');
    await waitFor(() => expect(stored()).toEqual(['terminal', 'command', 'tray', 'processes', 'mic', 'sound', 'snip']));
    expect(env.ipc.argsOf('show_process_manager')).toHaveLength(0);
  });

  it('clamps at both ends without wrapping, saving or announcing', async () => {
    await mount();
    const terminal = control('Open persistent terminal');
    terminal.focus();
    await key(terminal, 'ArrowLeft');
    await settle();
    expect(controlSaves()).toHaveLength(0);
    expect(stored()).toBeNull();
    expect(itemOrder()).toEqual(DEFAULT);
    expect(document.activeElement).toBe(terminal);
    expect(liveText()).not.toMatch(/moved to position/);

    const snip = control('Capture screen region');
    snip.focus();
    await key(snip, 'ArrowRight');
    await settle();
    expect(controlSaves()).toHaveLength(0);
    expect(itemOrder()).toEqual(DEFAULT);
    expect(document.activeElement).toBe(snip);
    expect(liveText()).not.toMatch(/moved to position/);
  });

  it('requires exactly Alt+Shift+Left/Right: plain, Alt-only, Shift-only, Ctrl-extended and vertical arrows never reorder', async () => {
    await mount();
    const terminal = control('Open persistent terminal');
    terminal.focus();
    await key(terminal, 'ArrowRight', {});
    await key(terminal, 'ArrowRight', { altKey: true });
    await key(terminal, 'ArrowRight', { shiftKey: true });
    await key(terminal, 'ArrowRight', { altKey: true, shiftKey: true, ctrlKey: true });
    await key(terminal, 'ArrowDown', ALT_SHIFT);
    await settle();
    expect(controlSaves()).toHaveLength(0);
    expect(itemOrder()).toEqual(DEFAULT);
  });
});

describe('VIS-13 pinned folders', () => {
  it('Alt+Shift+ArrowLeft moves the focused pin earlier through reorder_pinned_stack_folders, keeps focus and announces it', async () => {
    await mount();
    const beta = pin('Beta');
    // Focused directly: the controller's remembered index is null, so the event target (not that index) must decide.
    beta.focus();
    expect(await key(beta, 'ArrowLeft')).toBe(false);
    await waitFor(() => expect(pinReorders()).toEqual([{ orderedPaths: ['C:\\work\\beta', 'C:\\work\\alpha', 'C:\\work\\gamma'] }]));
    await waitFor(() => expect(document.activeElement).toBe(pin('Beta')));
    await waitFor(() => expect(liveText()).toMatch(/Beta moved to position 1 of 3/));
  });

  it('Alt+Shift+ArrowRight moves one slot later; at the end and at the start it is clamped and writes nothing', async () => {
    await mount();
    const alpha = pin('Alpha');
    alpha.focus();
    await key(alpha, 'ArrowRight');
    await waitFor(() => expect(pinReorders()).toEqual([{ orderedPaths: ['C:\\work\\beta', 'C:\\work\\alpha', 'C:\\work\\gamma'] }]));
    await waitFor(() => expect(liveText()).toMatch(/Alpha moved to position 2 of 3/));
    expect(document.activeElement).toBe(pin('Alpha'));
    env.ipc.reset();
    const gamma = pin('Gamma');
    gamma.focus();
    await key(gamma, 'ArrowRight');
    const beta = pin('Beta'); // now first
    beta.focus();
    await key(beta, 'ArrowLeft');
    await settle();
    expect(pinReorders()).toHaveLength(0);
  });

  it('plain ArrowRight on the rail still only moves focus', async () => {
    await mount();
    const alpha = pin('Alpha');
    alpha.focus();
    await key(alpha, 'ArrowRight', {});
    await settle();
    expect(pinReorders()).toHaveLength(0);
    expect(liveText()).not.toMatch(/moved to position/);
  });
});

// ---- Review follow-ups: save failure, rapid moves versus stale feed frames, key repeat ---------------------------------
const pinNames = () => Array.from(document.querySelectorAll('button[data-path]')).map((node) => node.textContent?.trim());
/** The last "<name> moved to position N of M" the live region announced (null when none). */
const finalPosition = (text: string, name: string) => {
  const matches = [...text.matchAll(new RegExp(`${name} moved to position (\\d+) of (\\d+)`, 'g'))];
  return matches.length ? Number(matches[matches.length - 1][1]) : null;
};
/** Makes `reorder_pinned_stack_folders` wait on the test; each queued call applies its list to the feed when released. */
function holdPinReorders() {
  const queue: Array<() => void> = [];
  env.ipc.on('reorder_pinned_stack_folders', ({ orderedPaths }) => new Promise((resolve) => {
    queue.push(() => {
      env.setPins((orderedPaths as string[]).map((path) => PINS.find((entry) => entry.path === path)!));
      resolve([]);
    });
  }) as never);
  holds.push(queue);
  return { release: () => queue.shift()?.(), pending: () => queue.length };
}

describe('VIS-13 pin save failure and announcement ordering', () => {
  it('a rejected save restores the order, announces "could not be moved", never leaves "moved to position" last, and keeps focus', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    env.ipc.on('reorder_pinned_stack_folders', () => { throw new Error('write failed'); });
    const beta = pin('Beta');
    beta.focus();
    await key(beta, 'ArrowLeft');
    await waitFor(() => expect(pinReorders()).toHaveLength(1));
    await waitFor(() => expect(liveText()).toMatch(/Beta could not be moved/));
    await settle();
    expect(liveText()).not.toMatch(/moved to position/);
    expect(pinNames()).toEqual(['Alpha', 'Beta', 'Gamma']);
    expect(document.activeElement).toBe(pin('Beta'));
    errors.mockRestore();
  });

  it('the success announcement comes only after the save resolves', async () => {
    await mount();
    const held = holdPinReorders();
    const beta = pin('Beta');
    beta.focus();
    await key(beta, 'ArrowLeft');
    await waitFor(() => expect(held.pending()).toBe(1));
    await settle();
    expect(liveText()).not.toMatch(/moved to position/);
    held.release();
    await waitFor(() => expect(liveText()).toMatch(/Beta moved to position 1 of 3/));
    expect(document.activeElement).toBe(pin('Beta'));
  });
});

describe('VIS-13 rapid moves against stale feed frames', () => {
  it('pins: two quick Alt+Shift+Right presses with a stale stack-pins frame between them apply both moves', async () => {
    await mount();
    const held = holdPinReorders();
    const alpha = pin('Alpha');
    alpha.focus();
    await key(alpha, 'ArrowRight');
    await waitFor(() => expect(held.pending()).toBe(1));
    env.setPins(PINS); // Rust's pre-move list arrives before the first save committed
    await settle();
    await key(document.activeElement ?? pin('Alpha'), 'ArrowRight');
    for (let guard = 0; guard < 6; guard += 1) { held.release(); await settle(); }
    await waitFor(() => expect(pinNames()).toEqual(['Beta', 'Gamma', 'Alpha']));
    const saves = pinReorders();
    expect(saves[saves.length - 1]).toEqual({ orderedPaths: ['C:\\work\\beta', 'C:\\work\\gamma', 'C:\\work\\alpha'] });
    expect(finalPosition(liveText(), 'Alpha')).toBe(3);
    expect(document.activeElement).toBe(pin('Alpha'));
  });

  it('controls: two quick Alt+Shift+Right presses with a stale controlOrder frame between them apply both moves', async () => {
    await mount();
    const terminal = control('Open persistent terminal');
    terminal.focus();
    await key(terminal, 'ArrowRight');
    env.uiState.seed('controlOrder', DEFAULT); // a frame from before the first move
    await key(document.activeElement ?? control('Open persistent terminal'), 'ArrowRight');
    await waitFor(() => expect(stored()).toEqual(['command', 'tray', 'terminal', 'mic', 'processes', 'sound', 'snip']));
    expect(itemOrder()).toEqual(['command', 'tray', 'terminal', 'mic', 'processes', 'sound', 'snip']);
    expect(finalPosition(liveText(), 'Terminal')).toBe(3);
    expect(document.activeElement).toBe(control('Open persistent terminal'));
  });
});

describe('VIS-13 key repeat', () => {
  it('controls: a repeat keydown is either ignored or moves correctly, and the announcement matches the final order', async () => {
    await mount();
    const terminal = control('Open persistent terminal');
    terminal.focus();
    await key(terminal, 'ArrowRight');
    expect(await key(document.activeElement as Element, 'ArrowRight', { ...ALT_SHIFT, repeat: true })).toBe(false);
    await settle();
    await waitFor(() => expect(finalPosition(liveText(), 'Terminal')).not.toBeNull());
    expect(itemOrder().indexOf('terminal') + 1).toBe(finalPosition(liveText(), 'Terminal'));
    expect(stored()?.indexOf('terminal')).toBe(itemOrder().indexOf('terminal'));
    expect(document.activeElement).toBe(control('Open persistent terminal'));
  });

  it('pins: a repeat keydown is either ignored or moves correctly, and the announcement matches the final order', async () => {
    await mount();
    const alpha = pin('Alpha');
    alpha.focus();
    await key(alpha, 'ArrowRight');
    await waitFor(() => expect(finalPosition(liveText(), 'Alpha')).toBe(2));
    expect(await key(document.activeElement as Element, 'ArrowRight', { ...ALT_SHIFT, repeat: true })).toBe(false);
    await settle();
    await waitFor(() => expect(pinNames().indexOf('Alpha') + 1).toBe(finalPosition(liveText(), 'Alpha')));
    await waitFor(() => expect(pinReorders().length).toBeGreaterThan(0));
    const saves = pinReorders();
    const lastSaved = (saves[saves.length - 1].orderedPaths as string[]).map((path) => path.slice(path.lastIndexOf('\\') + 1).replace(/^./, (c) => c.toUpperCase()));
    expect(lastSaved).toEqual(pinNames());
  });
});

// ---- Feed freeze guard and pointer failure during a keyboard save ------------------------------------------------------
const DELTA = { id: 'd', name: 'Delta', path: 'C:\work\delta' };
/** A save that stays pending until afterEach rejects it (so the serial IPC queue is never poisoned for later tests). */
function hang(command: 'reorder_pinned_stack_folders' | 'save_ui_state') {
  env.ipc.on(command, (() => new Promise((_resolve, reject) => { hung.push(() => reject(new Error('released by test cleanup'))); })) as never);
}

describe('VIS-13 a save that never settles must not freeze the feed', () => {
  it('pins: after 5s a newer stack-pins frame is rendered although the reorder save is still pending', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    hang('reorder_pinned_stack_folders');
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] });
    const alpha = pin('Alpha');
    alpha.focus();
    await key(alpha, 'ArrowRight');
    await vi.advanceTimersByTimeAsync(50);
    expect(pinReorders()).toHaveLength(1);
    env.setPins([...PINS, DELTA]);
    await vi.advanceTimersByTimeAsync(5000);
    expect(pinNames()).toContain('Delta');
    errors.mockRestore();
  });

  it('controls: after 5s a newer controlOrder frame is rendered although the save is still pending', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    hang('save_ui_state');
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] });
    const terminal = control('Open persistent terminal');
    terminal.focus();
    await key(terminal, 'ArrowRight');
    await vi.advanceTimersByTimeAsync(50);
    expect(controlSaves()).toHaveLength(1);
    env.uiState.seed('controlOrder', ['snip', 'terminal', 'command', 'tray', 'mic', 'processes', 'sound']);
    await vi.advanceTimersByTimeAsync(5000);
    expect(itemOrder()).toEqual(['snip', 'terminal', 'command', 'tray', 'mic', 'processes', 'sound']);
    errors.mockRestore();
  });
});

describe('VIS-13 pointer reorder failing while a keyboard save is in flight', () => {
  let restoreRects: () => void = () => undefined;
  beforeEach(() => { restoreRects = stubSiblingRects(); });
  afterEach(() => restoreRects());

  it('ends on the feed\'s committed order with no "moved to position" as the final announcement', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    let calls = 0;
    env.ipc.on('reorder_pinned_stack_folders', (() => {
      calls += 1;
      if (calls === 1) return new Promise((_resolve, reject) => { hung.push(() => reject(new Error('keyboard save failed'))); });
      throw new Error('pointer save failed');
    }) as never);
    const alpha = pin('Alpha');
    alpha.focus();
    await key(alpha, 'ArrowRight'); // keyboard save #1 stays in flight
    await waitFor(() => expect(calls).toBe(1));
    const gamma = pin('Gamma');
    await fireEvent(gamma, pointerEvent('pointerdown', { x: 90 }));
    await fireEvent(gamma, pointerEvent('pointermove', { x: 94 }));
    await fireEvent(gamma, pointerEvent('pointermove', { x: 10 }));
    await fireEvent(gamma, pointerEvent('pointerup', { x: 10 }));
    // Both writes fail: Rust committed nothing, so the feed's original list is the truth.
    for (const settleHung of hung.splice(0)) settleHung();
    await waitFor(() => expect(calls).toBeGreaterThanOrEqual(2));
    await settle();
    await settle();
    expect(pinNames()).toEqual(['Alpha', 'Beta', 'Gamma']);
    expect(liveText()).not.toMatch(/moved to position/);
    errors.mockRestore();
  });
});

describe('VIS-13 a hung pin save that fails after the feed hold expired', () => {
  it('returns to the feed\'s committed order, announces "could not be moved" and keeps focus', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    await mount();
    let rejectSave: (error: Error) => void = () => undefined;
    env.ipc.on('reorder_pinned_stack_folders', (() => new Promise((_resolve, reject) => {
      rejectSave = reject;
      hung.push(() => reject(new Error('released by test cleanup')));
    })) as never);
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval'] });
    const alpha = pin('Alpha');
    alpha.focus();
    await key(alpha, 'ArrowRight'); // no feed frame follows: there is nothing to apply when the hold expires
    await vi.advanceTimersByTimeAsync(50);
    expect(pinReorders()).toHaveLength(1);
    expect(pinNames()).toEqual(['Beta', 'Alpha', 'Gamma']); // optimistic while pending
    await vi.advanceTimersByTimeAsync(5000);
    rejectSave(new Error('write failed'));
    await vi.advanceTimersByTimeAsync(100);
    expect(pinNames()).toEqual(['Alpha', 'Beta', 'Gamma']);
    expect(liveText()).toMatch(/Alpha could not be moved/);
    expect(liveText()).not.toMatch(/moved to position/);
    expect(document.activeElement).toBe(pin('Alpha'));
    errors.mockRestore();
  });
});
