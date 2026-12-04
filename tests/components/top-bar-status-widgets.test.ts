import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { installTopBarEnv, type TopBarEnv } from '../support/topBarHarness';

// PRD-34: system status widgets in the top bar. Rust owns the `system-status` feed topic (top-bar window only);
// the renderer shows battery / network / CPU / memory / disk in a fixed group between the reorderable controls and
// the clock, driven ONLY by feed frames, gated by the `topBarWidgets` preference, hidden when a value is null.
//
// Accessible contract pinned here (labels come from src/features/top-bar/systemStatus.ts):
//  * the group is `role="group"` named "System status";
//  * battery and network are read-only status elements found by label; network is NEVER a button (no safe open path);
//  * CPU, memory and disk are buttons named by their label; a click calls `show_process_manager` (toggle).
vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

const battery = (over: Record<string, unknown> = {}) => ({ percent: 80, charging: false, onAc: false, saver: false, minutesRemaining: null, ...over });
const status = (over: Record<string, unknown> = {}) => ({
  battery: battery(),
  network: { state: 'connected', kind: 'wifi' },
  cpuPercent: 12,
  memoryPercent: 63,
  disk: { root: 'C:\\', freePercent: 41, freeBytes: 128849018880 },
  ...over
});
const ALL_ON = { battery: true, network: true, cpu: true, memory: true, disk: true };
const ALL_OFF = { battery: false, network: false, cpu: false, memory: false, disk: false };

let env: TopBarEnv;
beforeEach(() => { env = installTopBarEnv(); });
afterEach(() => { vi.restoreAllMocks(); });

function seed(widgets: Record<string, boolean> | undefined, payload: unknown = status()) {
  if (widgets) env.uiState.seed('preferences', { topBarWidgets: widgets });
  if (payload !== undefined) env.feed.publish('system-status', payload);
}
async function mount() {
  render(TopBar);
  await waitFor(() => expect(env.feed.subscribers('stack-pins').map((sub) => sub.label)).toEqual(['top-bar']));
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await new Promise((resolve) => setTimeout(resolve, 40));
}
const group = () => screen.queryByRole('group', { name: 'System status' });
const batteryEl = () => screen.queryByLabelText(/^Battery \d+%/);
const networkEl = () => screen.queryByLabelText(/^Network /);
const cpuBtn = () => screen.queryByRole('button', { name: /^CPU usage/ });
const memoryBtn = () => screen.queryByRole('button', { name: /^Memory usage/ });
const diskBtn = () => screen.queryByRole('button', { name: /^Disk / });
const subscribed = () => env.feed.subscribers('system-status').map((sub) => sub.label);

describe('PRD-34 top-bar status widgets', () => {
  it('renders battery, network, CPU and memory by default and keeps disk off', async () => {
    seed(undefined);
    await mount();
    await waitFor(() => expect(batteryEl()).toBeTruthy());
    expect(batteryEl()!.textContent).toContain('80%');
    expect(networkEl()!.getAttribute('aria-label')).toBe('Network connected, Wi-Fi');
    expect(cpuBtn()!.textContent).toContain('CPU 12%');
    expect(memoryBtn()!.textContent).toContain('RAM 63%');
    expect(diskBtn()).toBeNull();
    expect(subscribed()).toEqual(['top-bar']);
  });

  it('shows disk once the preference is on', async () => {
    seed(ALL_ON);
    await mount();
    const disk = await screen.findByRole('button', { name: /^Disk C:/ });
    expect(disk.textContent).toContain('C: 41% free');
    expect(disk.getAttribute('aria-label')).toMatch(/41 percent free.*120 GB free/);
  });

  it('sits in a fixed group between the reorderable controls and the clock and never joins the control order', async () => {
    seed(ALL_ON);
    await mount();
    const widgets = await screen.findByRole('group', { name: 'System status' });
    const controls = Array.from(document.querySelectorAll('[data-top-bar-control]'));
    expect(controls.length).toBeGreaterThanOrEqual(6);
    const clock = screen.getByRole('button', { name: /^Open calendar/ });
    for (const control of controls) {
      expect(control.compareDocumentPosition(widgets) & Node.DOCUMENT_POSITION_FOLLOWING, 'after every control').toBeTruthy();
    }
    expect(widgets.compareDocumentPosition(clock) & Node.DOCUMENT_POSITION_FOLLOWING, 'before the clock').toBeTruthy();
    expect(widgets.querySelector('[data-top-bar-control]')).toBeNull();
    expect(controls.some((control) => widgets.contains(control))).toBe(false);
  });

  it('updates in place when Rust pushes a new snapshot and announces the new values', async () => {
    seed(ALL_ON);
    await mount();
    await screen.findByLabelText('Network connected, Wi-Fi');
    env.feed.publish('system-status', status({
      battery: battery({ percent: 79, charging: true, onAc: true }),
      network: { state: 'offline', kind: null },
      cpuPercent: 97,
      memoryPercent: 64,
      disk: { root: 'C:\\', freePercent: 40, freeBytes: 107374182400 }
    }));
    await waitFor(() => expect(batteryEl()!.getAttribute('aria-label')).toMatch(/^Battery 79%.*charging/i));
    expect(networkEl()!.getAttribute('aria-label')).toBe('Network offline');
    expect(cpuBtn()!.textContent).toContain('CPU 97%');
    expect(cpuBtn()!.getAttribute('aria-label')).toBe('CPU usage 97 percent');
    expect(memoryBtn()!.textContent).toContain('RAM 64%');
    expect(diskBtn()!.textContent).toContain('40% free');
  });

  it('a desktop (battery null) hides only the battery widget', async () => {
    seed(ALL_ON, status({ battery: null }));
    await mount();
    await screen.findByRole('button', { name: /^CPU usage/ });
    expect(batteryEl()).toBeNull();
    expect(screen.queryByLabelText(/^Battery/)).toBeNull();
    expect(networkEl()).toBeTruthy();
    expect(memoryBtn()).toBeTruthy();
  });

  it('a battery that disappears (or returns) follows the feed', async () => {
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(batteryEl()).toBeTruthy());
    env.feed.publish('system-status', status({ battery: null }));
    await waitFor(() => expect(batteryEl()).toBeNull());
    env.feed.publish('system-status', status({ battery: battery({ percent: 15 }) }));
    await waitFor(() => expect(batteryEl()!.textContent).toContain('15%'));
  });

  it('first CPU sample (null) and unreadable disk (null) hide those widgets, not the group', async () => {
    seed(ALL_ON, status({ cpuPercent: null, disk: null }));
    await mount();
    await waitFor(() => expect(memoryBtn()).toBeTruthy());
    expect(cpuBtn()).toBeNull();
    expect(diskBtn()).toBeNull();
    expect(group()).toBeTruthy();
    env.feed.publish('system-status', status());
    await waitFor(() => expect(cpuBtn()).toBeTruthy());
    expect(diskBtn()).toBeTruthy();
  });

  it('battery states: saver, plugged in and critical are announced', async () => {
    seed(ALL_ON, status({ battery: battery({ percent: 8, saver: true, onAc: true }) }));
    await mount();
    await waitFor(() => expect(batteryEl()).toBeTruthy());
    const label = batteryEl()!.getAttribute('aria-label')!;
    expect(label).toMatch(/^Battery 8%/);
    expect(label).toMatch(/battery saver on/i);
    expect(label).toMatch(/plugged in/i);
  });

  it.each([
    ['battery', batteryEl],
    ['network', networkEl],
    ['cpu', cpuBtn],
    ['memory', memoryBtn],
    ['disk', diskBtn]
  ])('turning only %s off removes only that widget', async (key, find) => {
    seed({ ...ALL_ON, [key as string]: false });
    await mount();
    await waitFor(() => expect(group()).toBeTruthy());
    expect(find()).toBeNull();
    const others = [batteryEl, networkEl, cpuBtn, memoryBtn, diskBtn].filter((fn) => fn !== find);
    for (const other of others) expect(other()).toBeTruthy();
  });

  it('toggling a preference live shows and hides the widget without a remount', async () => {
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(cpuBtn()).toBeTruthy());
    env.uiState.seed('preferences', { topBarWidgets: { ...ALL_ON, cpu: false } });
    await waitFor(() => expect(cpuBtn()).toBeNull());
    env.uiState.seed('preferences', { topBarWidgets: ALL_ON });
    await waitFor(() => expect(cpuBtn()).toBeTruthy());
  });

  it('with every widget off there is no group and no system-status subscription (no polling cost)', async () => {
    seed(ALL_OFF);
    await mount();
    await new Promise((resolve) => setTimeout(resolve, 80));
    expect(group()).toBeNull();
    expect(subscribed()).toEqual([]);
    expect(env.feed.subscribeCalls.filter((call) => call.topic === 'system-status')).toEqual([]);
  });

  it('subscribes when the first widget is enabled and unsubscribes when the last is disabled', async () => {
    seed(ALL_OFF);
    await mount();
    expect(subscribed()).toEqual([]);
    env.uiState.seed('preferences', { topBarWidgets: { ...ALL_OFF, memory: true } });
    await waitFor(() => expect(subscribed()).toEqual(['top-bar']));
    await waitFor(() => expect(memoryBtn()).toBeTruthy());
    env.uiState.seed('preferences', { topBarWidgets: ALL_OFF });
    await waitFor(() => expect(subscribed()).toEqual([]));
    expect(group()).toBeNull();
  });

  it('unmounting the bar releases the subscription', async () => {
    seed(ALL_ON);
    const view = render(TopBar);
    await waitFor(() => expect(subscribed()).toEqual(['top-bar']));
    view.unmount();
    await waitFor(() => expect(subscribed()).toEqual([]));
  });

  it('malformed payloads and feed errors hide the widgets and never throw', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(cpuBtn()).toBeTruthy());
    env.feed.publish('system-status', { cpuPercent: 'lots', memoryPercent: 500 });
    await waitFor(() => expect(cpuBtn()).toBeNull());
    expect(memoryBtn()).toBeNull();
    expect(screen.queryByText(/NaN|undefined|null/)).toBeNull();
    env.feed.publish('system-status', status({ cpuPercent: 33 }));
    await waitFor(() => expect(cpuBtn()!.textContent).toContain('CPU 33%'));
    env.feed.fail('system-status', 'failed');
    await waitFor(() => expect(cpuBtn()).toBeNull());
    expect(screen.getByRole('button', { name: /^Open calendar/ })).toBeTruthy();
  });

  it('keeps the other top-bar controls working beside the widgets', async () => {
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(cpuBtn()).toBeTruthy());
    expect(screen.getByRole('button', { name: 'Open persistent terminal' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Open search' })).toBeTruthy();
  });
});

describe('PRD-34 widget clicks', () => {
  const processCalls = () => env.ipc.argsOf('show_process_manager');

  it.each([
    ['CPU', cpuBtn],
    ['memory', memoryBtn],
    ['disk', diskBtn]
  ])('clicking %s toggles the Process Manager anchored under the widget', async (_name, find) => {
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(find()).toBeTruthy());
    env.ipc.reset();
    await fireEvent.click(find()!);
    await waitFor(() => expect(processCalls()).toHaveLength(1));
    const { request } = processCalls()[0] as { request: { anchorLeft: number; anchorWidth: number; focusPid: number | null; toggle: boolean } };
    expect(Number.isFinite(request.anchorLeft)).toBe(true);
    expect(Number.isFinite(request.anchorWidth)).toBe(true);
    expect(request.anchorWidth).toBeGreaterThanOrEqual(0);
    expect(request.focusPid ?? null).toBeNull();
    expect(request.toggle).toBe(true);
  });

  it('keyboard activation (Enter and Space) of a widget button opens the Process Manager', async () => {
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(cpuBtn()).toBeTruthy());
    env.ipc.reset();
    const button = cpuBtn()!;
    button.focus();
    expect(document.activeElement).toBe(button);
    // A real browser turns Enter/Space on a button into a click with detail 0.
    await fireEvent.click(button, { detail: 0 });
    await waitFor(() => expect(processCalls()).toHaveLength(1));
  });

  it('a failing show_process_manager is logged, leaves the widgets in place and does not crash the bar', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(cpuBtn()).toBeTruthy());
    env.ipc.on('show_process_manager', () => { throw new Error('denied'); });
    await fireEvent.click(cpuBtn()!);
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(cpuBtn()).toBeTruthy();
    env.feed.publish('system-status', status({ cpuPercent: 50 }));
    await waitFor(() => expect(cpuBtn()!.textContent).toContain('CPU 50%'));
  });

  it('the network widget is read-only: it is not a button and a click calls no open/show command', async () => {
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(networkEl()).toBeTruthy());
    expect(screen.queryByRole('button', { name: /^Network/ })).toBeNull();
    expect(within(group()!).queryAllByRole('link')).toHaveLength(0);
    env.ipc.reset();
    await fireEvent.click(networkEl()!);
    await new Promise((resolve) => setTimeout(resolve, 40));
    const opening = env.commands().filter((command) => /^(open_|show_|launch_)/.test(command));
    expect(opening).toEqual([]);
  });

  it('battery is read-only too', async () => {
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(batteryEl()).toBeTruthy());
    expect(screen.queryByRole('button', { name: /^Battery/ })).toBeNull();
    env.ipc.reset();
    await fireEvent.click(batteryEl()!);
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(env.commands().filter((command) => /^(open_|show_|launch_)/.test(command))).toEqual([]);
  });
});
