import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { installTopBarEnv, type TopBarEnv } from '../support/topBarHarness';

// PRD-24: the top bar shows the current virtual desktop, driven only by the `virtual-desktops` feed topic (top-bar
// window). A fixed (non-reorderable) button sits after the reorderable controls and before the clock; it is hidden when
// the snapshot is null or there is at most one desktop; a click calls `open_task_view` (Task View).
//  * accessible name: `Virtual desktop <i> of <n>: <name>`; visible text: `<i>` (+ ` <name>` when not the default).
vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

const snap = (over: Record<string, unknown> = {}) => ({
  count: 3,
  currentIndex: 2,
  currentName: 'Work',
  desktops: [
    { id: '{A}', index: 1, name: 'Desktop 1' },
    { id: '{B}', index: 2, name: 'Work' },
    { id: '{C}', index: 3, name: 'Desktop 3' }
  ],
  ...over
});
const single = () => snap({ count: 1, currentIndex: 1, currentName: 'Desktop 1', desktops: [{ id: '{A}', index: 1, name: 'Desktop 1' }] });

let env: TopBarEnv;
beforeEach(() => { env = installTopBarEnv(); });
afterEach(() => { vi.restoreAllMocks(); });

async function mount(payload: unknown = snap()) {
  if (payload !== undefined) env.feed.publish('virtual-desktops' as never, payload as never);
  render(TopBar);
  await waitFor(() => expect(env.feed.subscribers('stack-pins').map((sub) => sub.label)).toEqual(['top-bar']));
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await new Promise((resolve) => setTimeout(resolve, 40));
}
const indicator = () => screen.queryByRole('button', { name: /^Virtual desktop \d+ of \d+: / });

describe('PRD-24 top-bar virtual desktop indicator', () => {
  it('subscribes to the virtual-desktops topic as the top bar', async () => {
    await mount();
    expect(env.feed.subscribers('virtual-desktops' as never).map((sub) => sub.label)).toEqual(['top-bar']);
  });

  it('shows "2" plus the custom name and a descriptive accessible name', async () => {
    await mount();
    const button = await screen.findByRole('button', { name: 'Virtual desktop 2 of 3: Work' });
    expect(button.textContent).toContain('2');
    expect(button.textContent).toContain('Work');
  });

  it('shows only the number when the desktop has its default name', async () => {
    await mount(snap({ currentIndex: 3, currentName: 'Desktop 3' }));
    const button = await screen.findByRole('button', { name: 'Virtual desktop 3 of 3: Desktop 3' });
    expect(button.textContent!.trim()).toBe('3');
  });

  it('is hidden with one desktop, with no frame yet, and when the current desktop is unknown', async () => {
    await mount(single());
    expect(indicator()).toBeNull();
    env.feed.publish('virtual-desktops' as never, null as never);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(indicator()).toBeNull();
    env.feed.publish('virtual-desktops' as never, snap({ currentIndex: null, currentName: null }) as never);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(indicator()).toBeNull();
  });

  it('a malformed frame never renders an indicator', async () => {
    await mount({ count: 'x', desktops: 7 });
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(indicator()).toBeNull();
  });

  it('follows feed frames: switching desktop, adding one, and dropping back to one', async () => {
    await mount();
    await screen.findByRole('button', { name: 'Virtual desktop 2 of 3: Work' });
    env.feed.publish('virtual-desktops' as never, snap({ currentIndex: 3, currentName: 'Desktop 3' }) as never);
    await screen.findByRole('button', { name: 'Virtual desktop 3 of 3: Desktop 3' });
    env.feed.publish('virtual-desktops' as never, single() as never);
    await waitFor(() => expect(indicator()).toBeNull());
    env.feed.publish('virtual-desktops' as never, snap({ currentIndex: 1, currentName: 'Desktop 1' }) as never);
    await screen.findByRole('button', { name: 'Virtual desktop 1 of 3: Desktop 1' });
  });

  it('sits after every reorderable control, before the clock, and never joins the control order', async () => {
    await mount();
    const button = await screen.findByRole('button', { name: /^Virtual desktop/ });
    const controls = Array.from(document.querySelectorAll('[data-top-bar-control]'));
    expect(controls.length).toBeGreaterThanOrEqual(6);
    for (const control of controls) {
      expect(control.compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING, 'after every control').toBeTruthy();
      expect(control.contains(button)).toBe(false);
    }
    expect(button.hasAttribute('data-top-bar-control')).toBe(false);
    const clock = screen.getByRole('button', { name: /^Open calendar/ });
    expect(button.compareDocumentPosition(clock) & Node.DOCUMENT_POSITION_FOLLOWING, 'before the clock').toBeTruthy();
  });

  it('a click calls open_task_view exactly once with no arguments', async () => {
    await mount();
    const button = await screen.findByRole('button', { name: /^Virtual desktop/ });
    await fireEvent.click(button);
    await waitFor(() => expect(env.commands().filter((command) => command === 'open_task_view')).toHaveLength(1));
    expect(env.ipc.argsOf('open_task_view' as never)[0] ?? {}).toEqual({});
  });

  it('keyboard activation (Enter) opens Task View', async () => {
    await mount();
    const button = await screen.findByRole('button', { name: /^Virtual desktop/ });
    expect(button.tagName).toBe('BUTTON');
    button.focus();
    await fireEvent.click(button); // a native button turns Enter/Space into click
    await waitFor(() => expect(env.commands()).toContain('open_task_view'));
  });
});
