import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import BottomBar from '../../src/components/BottomBar.svelte';
import { installBottomBarEnv, win, type BottomBarEnv, type TaskWindow } from '../support/bottomBarHarness';
import { pointerEvent, stubSiblingRects } from '../support/topBarHarness';

// VIS-13 (task groups) and VIS-17 (active task state) on the production BottomBar with mocked IPC.
//
// Scope note for VIS-13: only task GROUPS are pointer-reorderable on the bottom bar (TaskGroupDragController, in-memory
// `TaskbarModel.groupOrder`; nothing is persisted). Launchers have no reorder surface at all (`launcherOrder` is only
// reconciled against the Explorer launcher list and used to sort the Quick Launch menu), so there is nothing to give a
// keyboard path to and no launcher test exists. The keyboard path must therefore mutate `model.groupOrder` exactly as the
// pointer path does and must not invent a save: a later window snapshot has to keep the user's order.
let env: BottomBarEnv;
beforeEach(() => {
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(800);
});

const trio = () => [
  win('1', { processName: 'Alpha', title: 'Doc A', isActive: true }),
  win('2', { processName: 'Beta', title: 'Doc B' }),
  win('3', { processName: 'Gamma', title: 'Doc C' })
];

async function mount(windows: TaskWindow[] = trio()) {
  env = installBottomBarEnv({ windows });
  render(BottomBar);
  await waitFor(() => expect(env.feed.subscribers('taskbar-windows').map((sub) => sub.label)).toEqual(['bottom-bar']));
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await new Promise((resolve) => setTimeout(resolve, 30));
  env.ipc.reset();
}
const ALT_SHIFT = { altKey: true, shiftKey: true };
const key = (target: Element, name: string, init: KeyboardEventInit = ALT_SHIFT) => fireEvent.keyDown(target, { key: name, ...init });
const tile = (title: string) => screen.getByRole('button', { name: new RegExp(title) });
const settle = () => new Promise((resolve) => setTimeout(resolve, 40));
const liveText = () => Array.from(document.querySelectorAll('[aria-live="polite"], [role="status"]')).map((node) => node.textContent ?? '').join(' | ');
const visualOrder = () => Array.from(document.querySelectorAll<HTMLElement>('[data-task-group-key]'))
  .map((element) => ({ label: element.getAttribute('aria-label') ?? '', order: Number.parseInt(element.style.order || '0', 10) }))
  .sort((a, b) => a.order - b.order).map((entry) => entry.label.split(',')[0]);

describe('VIS-13 task group keyboard reorder', () => {
  it('Alt+Shift+ArrowRight moves the focused tile\'s group one slot, keeps focus on it and announces the position', async () => {
    await mount();
    const alpha = tile('Doc A');
    alpha.focus();
    expect(await key(alpha, 'ArrowRight')).toBe(false);
    await waitFor(() => expect(visualOrder()).toEqual(['Beta', 'Alpha', 'Gamma']));
    expect(document.activeElement).toBe(tile('Doc A'));
    await waitFor(() => expect(liveText()).toMatch(/Alpha moved to position 2 of 3/));
  });

  it('Alt+Shift+ArrowLeft moves one slot earlier and a later window snapshot keeps the chosen order', async () => {
    await mount();
    const gamma = tile('Doc C');
    gamma.focus();
    await key(gamma, 'ArrowLeft');
    await waitFor(() => expect(visualOrder()).toEqual(['Alpha', 'Gamma', 'Beta']));
    expect(document.activeElement).toBe(tile('Doc C'));
    await env.snapshot(trio().map((entry) => ({ ...entry, title: `${entry.title}!` })));
    await waitFor(() => expect(tile('Doc C!')).toBeTruthy());
    expect(visualOrder()).toEqual(['Alpha', 'Gamma', 'Beta']);
  });

  it('a capsule (multi-window group) moves as one unit', async () => {
    await mount([
      win('1', { processName: 'Editor', title: 'E1' }), win('2', { processName: 'Editor', title: 'E2' }),
      win('3', { processName: 'Solo', title: 'Solo doc', isActive: true })
    ]);
    const capsule = document.querySelector<HTMLElement>('.task-capsule');
    expect(capsule).not.toBeNull();
    capsule!.focus();
    await key(capsule!, 'ArrowRight');
    await waitFor(() => expect(visualOrder()).toEqual(['Solo', 'Editor']));
    expect(document.activeElement).toBe(document.querySelector('.task-capsule'));
    await waitFor(() => expect(liveText()).toMatch(/Editor moved to position 2 of 2/));
  });

  it('is clamped at both ends: no wrap, no announcement, focus stays', async () => {
    await mount();
    const gamma = tile('Doc C');
    gamma.focus();
    await key(gamma, 'ArrowRight');
    const alpha = tile('Doc A');
    alpha.focus();
    await key(alpha, 'ArrowLeft');
    await settle();
    expect(visualOrder()).toEqual(['Alpha', 'Beta', 'Gamma']);
    expect(document.activeElement).toBe(alpha);
    expect(liveText()).not.toMatch(/moved to position/);
  });

  it('plain arrows still only move focus along the strip and never reorder', async () => {
    await mount();
    const alpha = tile('Doc A');
    alpha.focus();
    await key(alpha, 'ArrowRight', {});
    expect(document.activeElement).toBe(tile('Doc B'));
    await key(document.activeElement as Element, 'ArrowRight', { altKey: true });
    await key(document.activeElement as Element, 'ArrowRight', { shiftKey: true });
    await settle();
    expect(visualOrder()).toEqual(['Alpha', 'Beta', 'Gamma']);
  });

  it('Alt+Shift+Arrow does not move focus to a neighbour (it is not the roving-focus gesture)', async () => {
    await mount();
    const beta = tile('Doc B');
    beta.focus();
    await key(beta, 'ArrowRight');
    await waitFor(() => expect(document.activeElement).toBe(tile('Doc B')));
  });
});

describe('VIS-17 active task state', () => {
  it('the active window tile exposes aria-current="true"; inactive tiles carry no aria-current at all', async () => {
    await mount();
    expect(tile('Doc A').getAttribute('aria-current')).toBe('true');
    expect(tile('Doc B').hasAttribute('aria-current')).toBe(false);
    expect(tile('Doc C').hasAttribute('aria-current')).toBe(false);
  });

  it('aria-current follows the foreground window when the snapshot changes', async () => {
    await mount();
    await env.snapshot([
      win('1', { processName: 'Alpha', title: 'Doc A' }),
      win('2', { processName: 'Beta', title: 'Doc B', isActive: true }),
      win('3', { processName: 'Gamma', title: 'Doc C' })
    ]);
    await waitFor(() => expect(tile('Doc B').getAttribute('aria-current')).toBe('true'));
    expect(tile('Doc A').hasAttribute('aria-current')).toBe(false);
  });

  it('with no foreground window no task button has aria-current', async () => {
    await mount([win('1', { processName: 'Alpha', title: 'Doc A' }), win('2', { processName: 'Beta', title: 'Doc B' })]);
    expect(document.querySelectorAll('.task-button[aria-current]')).toHaveLength(0);
  });

  it('a capsule exposes aria-current="true" only when its group contains the active window', async () => {
    await mount([
      win('1', { processName: 'Editor', title: 'E1' }), win('2', { processName: 'Editor', title: 'E2', isActive: true }),
      win('3', { processName: 'Other', title: 'O1' }), win('4', { processName: 'Other', title: 'O2' })
    ]);
    const capsules = Array.from(document.querySelectorAll<HTMLElement>('.task-capsule'));
    expect(capsules).toHaveLength(2);
    const byLabel = (label: string) => capsules.find((capsule) => capsule.textContent?.includes(label))!;
    expect(byLabel('Editor').getAttribute('aria-current')).toBe('true');
    expect(byLabel('Other').hasAttribute('aria-current')).toBe(false);
  });
});

describe('VIS-13 task group drag guard', () => {
  let restoreRects: () => void = () => undefined;
  beforeEach(() => { restoreRects = stubSiblingRects(); });
  afterEach(() => restoreRects());

  it('Alt+Shift+Arrow during a pointer drag changes nothing and announces nothing; cancelling restores the original order', async () => {
    await mount();
    const alpha = tile('Doc A');
    await fireEvent(alpha, pointerEvent('pointerdown', { x: 10 }));
    await fireEvent(alpha, pointerEvent('pointermove', { x: 14 }));
    await fireEvent(alpha, pointerEvent('pointermove', { x: 60 }));
    const duringDrag = visualOrder();
    expect(duringDrag).toEqual(['Beta', 'Alpha', 'Gamma']); // drag preview
    alpha.focus();
    await key(alpha, 'ArrowRight');
    await key(alpha, 'ArrowLeft');
    await settle();
    expect(visualOrder()).toEqual(duringDrag);
    expect(liveText()).not.toMatch(/moved to position/);
    await fireEvent.keyDown(document.body, { key: 'Escape' });
    await waitFor(() => expect(visualOrder()).toEqual(['Alpha', 'Beta', 'Gamma']));
    expect(liveText()).not.toMatch(/moved to position/);
  });
});
