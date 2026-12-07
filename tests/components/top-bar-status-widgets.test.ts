import { cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { installTopBarEnv, type TopBarEnv } from '../support/topBarHarness';

// PRD-34 (island pill update): the top bar keeps battery, network and disk. The CPU and memory chips moved into the island
// pill/panel (tests/components/top-bar-island-pill.test.ts, island-panel-surface.test.ts): `cpu`/`memory` flags still parse
// but never render a chip, and the pill (while `mediaWidget` is on) also holds the `system-status` subscription, so the
// "no subscription" cases below turn `mediaWidget` off as well.
// PRD-34: system status widgets in the top bar. Rust owns the `system-status` feed topic (top-bar window only);
// the renderer shows battery / network / CPU / memory / disk in a fixed group between the reorderable controls and
// the clock, driven ONLY by feed frames, gated by the `topBarWidgets` preference, hidden when a value is null.
//
// Accessible contract pinned here (labels come from src/features/top-bar/systemStatus.ts):
//  * the group is `role="group"` named "System status";
//  * battery and network are read-only status elements found by label; network is NEVER a button (no safe open path);
//  * disk is a button named by its label; a click calls `show_process_manager` (toggle). CPU / memory render nothing here.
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

function seed(widgets: Record<string, boolean> | undefined, payload: unknown = status(), mediaWidget?: boolean) {
  if (widgets) env.uiState.seed('preferences', { topBarWidgets: widgets, ...(mediaWidget === undefined ? {} : { mediaWidget }) });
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
  it('renders battery and network by default, never a CPU or memory chip, and keeps disk off', async () => {
    seed(undefined);
    await mount();
    await waitFor(() => expect(batteryEl()).toBeTruthy());
    expect(batteryEl()!.textContent).toContain('80%');
    expect(networkEl()!.getAttribute('aria-label')).toBe('Network connected, Wi-Fi');
    expect(cpuBtn()).toBeNull();
    expect(memoryBtn()).toBeNull();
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
    expect(diskBtn()!.textContent).toContain('40% free');
    expect(cpuBtn()).toBeNull();
    expect(memoryBtn()).toBeNull();
  });

  it('a desktop (battery null) hides only the battery widget', async () => {
    seed(ALL_ON, status({ battery: null }));
    await mount();
    await screen.findByRole('button', { name: /^Disk / });
    expect(batteryEl()).toBeNull();
    expect(screen.queryByLabelText(/^Battery/)).toBeNull();
    expect(networkEl()).toBeTruthy();
    expect(diskBtn()).toBeTruthy();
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

  it('an unreadable disk (null) hides that widget, not the group', async () => {
    seed(ALL_ON, status({ disk: null }));
    await mount();
    await waitFor(() => expect(networkEl()).toBeTruthy());
    expect(diskBtn()).toBeNull();
    expect(group()).toBeTruthy();
    env.feed.publish('system-status', status());
    await waitFor(() => expect(diskBtn()).toBeTruthy());
  });

  it('a null CPU sample never hides the other widgets', async () => {
    seed(ALL_ON, status({ cpuPercent: null }));
    await mount();
    await waitFor(() => expect(diskBtn()).toBeTruthy());
    expect(networkEl()).toBeTruthy();
    expect(batteryEl()).toBeTruthy();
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
    ['disk', diskBtn]
  ])('turning only %s off removes only that widget', async (key, find) => {
    seed({ ...ALL_ON, [key as string]: false });
    await mount();
    await waitFor(() => expect(group()).toBeTruthy());
    expect(find()).toBeNull();
    const others = [batteryEl, networkEl, diskBtn].filter((fn) => fn !== find);
    for (const other of others) expect(other()).toBeTruthy();
  });

  it('toggling a preference live shows and hides the widget without a remount', async () => {
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(diskBtn()).toBeTruthy());
    env.uiState.seed('preferences', { topBarWidgets: { ...ALL_ON, disk: false } });
    await waitFor(() => expect(diskBtn()).toBeNull());
    env.uiState.seed('preferences', { topBarWidgets: ALL_ON });
    await waitFor(() => expect(diskBtn()).toBeTruthy());
  });

  it('with every widget off and the island off there is no group and no system-status subscription (no polling cost)', async () => {
    seed(ALL_OFF, status(), false);
    await mount();
    await new Promise((resolve) => setTimeout(resolve, 80));
    expect(group()).toBeNull();
    expect(subscribed()).toEqual([]);
    expect(env.feed.subscribeCalls.filter((call) => call.topic === 'system-status')).toEqual([]);
  });

  it('subscribes when the first widget is enabled and unsubscribes when the last is disabled (island off)', async () => {
    seed(ALL_OFF, status(), false);
    await mount();
    expect(subscribed()).toEqual([]);
    env.uiState.seed('preferences', { mediaWidget: false, topBarWidgets: { ...ALL_OFF, disk: true } });
    await waitFor(() => expect(subscribed()).toEqual(['top-bar']));
    await waitFor(() => expect(diskBtn()).toBeTruthy());
    env.uiState.seed('preferences', { mediaWidget: false, topBarWidgets: ALL_OFF });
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
    await waitFor(() => expect(diskBtn()).toBeTruthy());
    env.feed.publish('system-status', { cpuPercent: 'lots', memoryPercent: 500 });
    await waitFor(() => expect(diskBtn()).toBeNull());
    expect(batteryEl()).toBeNull();
    expect(screen.queryByText(/NaN|undefined|null/)).toBeNull();
    env.feed.publish('system-status', status({ disk: { root: 'C:\\', freePercent: 33, freeBytes: 1024 } }));
    await waitFor(() => expect(diskBtn()!.textContent).toContain('33% free'));
    env.feed.fail('system-status', 'failed');
    await waitFor(() => expect(diskBtn()).toBeNull());
    expect(screen.getByRole('button', { name: /^Open calendar/ })).toBeTruthy();
  });

  it('keeps the other top-bar controls working beside the widgets', async () => {
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(diskBtn()).toBeTruthy());
    expect(screen.getByRole('button', { name: 'Open persistent terminal' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Open search' })).toBeTruthy();
  });
});

describe('PRD-34 widget clicks', () => {
  const processCalls = () => env.ipc.argsOf('show_process_manager');

  it.each([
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
    await waitFor(() => expect(diskBtn()).toBeTruthy());
    env.ipc.reset();
    const button = diskBtn()!;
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
    await waitFor(() => expect(diskBtn()).toBeTruthy());
    env.ipc.on('show_process_manager', () => { throw new Error('denied'); });
    await fireEvent.click(diskBtn()!);
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(diskBtn()).toBeTruthy();
    env.feed.publish('system-status', status({ disk: { root: 'C:\\', freePercent: 50, freeBytes: 1024 } }));
    await waitFor(() => expect(diskBtn()!.textContent).toContain('50% free'));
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

// Network hover card ("Spec sheet") lives in its own click-through native window `network-card` (the top-bar HWND is far too short
// to hold it). The TOP BAR keeps all data ownership: `get_network_details` read once per feed {state, kind} change and every 2 s while
// the card is open, the finished card model built here, and the hover/focus state machine. It only talks to Rust:
//  * `show_network_card { request: { anchorLeft, anchorWidth, card } }`  anchor = the readout's rect in CSS px relative to the bar;
//    `card` = NetworkCardModel { kind, signalBars, title, subtitle, chip, rows } exactly as `networkCardModel` returns it;
//    sent NETWORK_CARD_SHOW_DELAY_MS = 180 after the pointer rests (or on focus), and re-sent (update path) whenever the model
//    changes while open;
//  * `hide_network_card` (no args) NETWORK_CARD_HIDE_DELAY_MS = 150 after the pointer leaves, at once on blur / Escape / window
//    blur / widget off / network gone / unmount; never while closed or pending;
//  * the pointer may move INTO the card (it hides only after leaving the card's bounds): the card window reports `network-card:hover
//    { state: 'enter' | 'leave' }` through the Rust relay (delivered to this bar only). `enter` cancels a pending hide (state stays open),
//    `leave` starts the same 150 ms hide, re-entering the readout cancels it, and reports are ignored unless the card is open;
//  * the `network-card:closed` event (Rust dismissed it) resets the bar to closed without another hide.
// Seams for the implementer: both delays are exported from src/features/top-bar/topBarStatusWidgets.svelte.ts; the readout keeps
// role="img" + aria-label, gains tabindex="0", and `aria-describedby` points at an in-bar visually hidden description element
// (NOT aria-hidden, NOT `hidden`) holding "title", "subtitle", chip text and one "label: value" line per row, only when rows exist.
// There is no in-bar card markup any more (`[data-testid="network-card"]` / `.top-bar-network-card` must not exist).
const wifiNetDetails = (over: Record<string, unknown> = {}, wifi: Record<string, unknown> = {}) => ({
  connectivity: 'internet',
  metered: false,
  primary: {
    kind: 'wifi', name: 'Wi-Fi', description: 'Intel(R) Wi-Fi 6 AX201 160MHz', linkSpeedBps: 866_000_000,
    ipv4: '192.168.1.23/24', ipv6: '2001:db8::42', gateway: '192.168.1.1', dns: ['1.1.1.1', '8.8.8.8'],
    wifi: { ssid: 'Home-5G', signalQuality: 87, band: '5 GHz', channel: 44, standard: 'Wi-Fi 6', security: 'WPA3', ...wifi }
  },
  wifi: 'connected', ethernet: 'absent',
  ...over
});
const ethNetDetails = () => ({
  connectivity: 'internet', metered: false,
  primary: { kind: 'ethernet', name: 'Ethernet 2', description: 'Realtek PCIe GbE', linkSpeedBps: 1_000_000_000, ipv4: '10.0.0.7/24', ipv6: null, gateway: '10.0.0.1', dns: ['10.0.0.1'], wifi: null },
  wifi: 'absent', ethernet: 'connected'
});
const offlineNetDetails = () => ({ connectivity: 'none', metered: null, primary: null, wifi: 'disconnected', ethernet: 'absent' });

const WIFI_CARD = {
  kind: 'wifi', signalBars: 4, title: 'Home-5G', subtitle: 'Connected',
  chip: { tone: 'neutral', text: 'WPA3', shield: true },
  rows: [
    { label: 'Band / ch', value: '5 GHz · 44' }, { label: 'Standard', value: 'Wi-Fi 6' }, { label: 'Link speed', value: '866 Mbps' },
    { label: 'IPv4', value: '192.168.1.23/24' }, { label: 'IPv6', value: '2001:db8::42' }, { label: 'Gateway', value: '192.168.1.1' },
    { label: 'DNS', value: '1.1.1.1, 8.8.8.8' }, { label: 'Adapter', value: 'Intel(R) Wi-Fi 6 AX201 160MHz' }
  ]
};
const READOUT_RECT = { left: 1180, width: 18 };
type ShowRequest = { anchorLeft: number; anchorWidth: number; card: Record<string, any> };

const detailCalls = () => env.ipc.argsOf('get_network_details' as never);
const showCalls = () => env.ipc.argsOf('show_network_card' as never) as Array<{ request: ShowRequest }>;
const hideCalls = () => env.ipc.argsOf('hide_network_card' as never);
const lastCard = () => showCalls().at(-1)?.request.card;
const settleMs = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
const WAIT = { timeout: 2500 };

describe('network hover card (native window driven from the top bar)', () => {
  let restoreRect: () => void;
  beforeEach(() => {
    const original = Element.prototype.getBoundingClientRect;
    Element.prototype.getBoundingClientRect = function (this: Element) {
      if (this.classList.contains('top-bar-widget-network')) {
        return { x: READOUT_RECT.left, y: 2, left: READOUT_RECT.left, top: 2, right: READOUT_RECT.left + READOUT_RECT.width, bottom: 20, width: READOUT_RECT.width, height: 18, toJSON: () => ({}) } as DOMRect;
      }
      return original.call(this);
    };
    restoreRect = () => { Element.prototype.getBoundingClientRect = original; };
  });
  afterEach(() => restoreRect());

  async function mountNetwork(details: unknown = wifiNetDetails(), payload: unknown = status()) {
    env.ipc.on('get_network_details' as never, (async () => (typeof details === 'function' ? (details as () => unknown)() : details)) as never);
    env.ipc.on('show_network_card' as never, (() => undefined) as never);
    env.ipc.on('hide_network_card' as never, (() => undefined) as never);
    seed(ALL_ON, payload);
    await mount();
    await waitFor(() => expect(networkEl()).toBeTruthy());
    await waitFor(() => expect(detailCalls().length).toBeGreaterThanOrEqual(1));
    await settleMs(30);
  }
  /** Hover and wait until the card has been sent with `rows` rows (details loaded). */
  async function openCard(user: ReturnType<typeof userEvent.setup>, rows = true) {
    await user.hover(networkEl()!);
    await waitFor(() => expect(showCalls().length).toBeGreaterThanOrEqual(1), WAIT);
    if (rows) await waitFor(() => expect(lastCard()!.rows.length).toBeGreaterThan(0), WAIT);
  }

  it('reads details once on mount, never while closed, and once more per feed {state, kind} change', async () => {
    await mountNetwork();
    await settleMs(300);
    expect(detailCalls()).toHaveLength(1);
    expect(detailCalls()[0]).toEqual({});
    env.feed.publish('system-status', status({ cpuPercent: 55, memoryPercent: 70, battery: battery({ percent: 70 }) }));
    await settleMs(200);
    expect(detailCalls()).toHaveLength(1);
    env.feed.publish('system-status', status({ network: { state: 'connected', kind: 'ethernet' } }));
    await waitFor(() => expect(detailCalls()).toHaveLength(2));
    env.feed.publish('system-status', status({ network: { state: 'offline', kind: null } }));
    await waitFor(() => expect(detailCalls()).toHaveLength(3));
    expect(showCalls()).toHaveLength(0);
    expect(hideCalls()).toHaveLength(0);
  });

  it('does not call get_network_details, show or hide at all while the network widget is off', async () => {
    env.ipc.on('get_network_details' as never, (async () => wifiNetDetails()) as never);
    seed({ ...ALL_ON, network: false });
    await mount();
    await waitFor(() => expect(batteryEl()).toBeTruthy());
    await settleMs(300);
    expect(networkEl()).toBeNull();
    expect(detailCalls()).toHaveLength(0);
    expect(env.commands().filter((command) => /network_card/.test(command))).toEqual([]);
  });

  it('there is no in-bar card markup any more: the card is the native window', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    expect(document.querySelector('[data-testid="network-card"]')).toBeNull();
    expect(document.querySelector('.top-bar-network-card')).toBeNull();
    expect(document.querySelectorAll('dt')).toHaveLength(0);
  });

  it('shows after the pointer rests (not before), with the readout rect and the exact card model', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await user.hover(networkEl()!);
    await settleMs(90);
    expect(showCalls(), 'open delay is 180 ms').toHaveLength(0);
    await waitFor(() => expect(showCalls().length).toBeGreaterThanOrEqual(1), WAIT);
    await waitFor(() => expect(lastCard()!.rows.length).toBe(8), WAIT);
    const { request } = showCalls().at(-1)!;
    expect(request.anchorLeft).toBe(READOUT_RECT.left);
    expect(request.anchorWidth).toBe(READOUT_RECT.width);
    expect(request.card).toEqual(WIFI_CARD);
    expect(Object.keys(request).sort()).toEqual(['anchorLeft', 'anchorWidth', 'card']);
    expect(hideCalls()).toHaveLength(0);
  });

  it('is as fast as the task previews: the show is sent within 320 ms of the pointer resting (180 ms delay, not 400)', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await user.hover(networkEl()!);
    await waitFor(() => expect(showCalls().length).toBeGreaterThanOrEqual(1), { timeout: 320, interval: 10 });
  });

  it('a pointer that leaves before the delay never shows the card and never sends a hide', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await user.hover(networkEl()!);
    await settleMs(80);
    await user.unhover(networkEl()!);
    await settleMs(500);
    expect(showCalls()).toHaveLength(0);
    expect(hideCalls()).toHaveLength(0);
  });

  it('sends the Ethernet card for an Ethernet feed (no signal bars, no Wi-Fi rows, Online chip)', async () => {
    await mountNetwork(ethNetDetails(), status({ network: { state: 'connected', kind: 'ethernet' } }));
    const user = userEvent.setup();
    await openCard(user);
    expect(lastCard()).toEqual({
      kind: 'ethernet', signalBars: null, title: 'Ethernet 2', subtitle: 'Connected', chip: { tone: 'ok', text: 'Online', shield: false },
      rows: [
        { label: 'Link speed', value: '1 Gbps' }, { label: 'IPv4', value: '10.0.0.7/24' }, { label: 'Gateway', value: '10.0.0.1' },
        { label: 'DNS', value: '10.0.0.1' }, { label: 'Adapter', value: 'Realtek PCIe GbE' }
      ]
    });
  });

  it('metered and no-internet states reach the card as the warn chip and the limited subtitle', async () => {
    await mountNetwork(wifiNetDetails({ metered: true }));
    const user = userEvent.setup();
    await openCard(user);
    expect(lastCard()!.chip).toEqual({ tone: 'warn', text: 'Metered', shield: false });
    await user.unhover(networkEl()!);
    await waitFor(() => expect(hideCalls()).toHaveLength(1), WAIT);
    env.ipc.on('get_network_details' as never, (async () => wifiNetDetails({ connectivity: 'local', metered: true })) as never);
    env.feed.publish('system-status', status({ network: { state: 'connected', kind: 'wifi' }, cpuPercent: 1 }));
    await user.hover(networkEl()!);
    await waitFor(() => expect(showCalls().length).toBeGreaterThanOrEqual(2), WAIT);
    env.feed.publish('system-status', status({ network: { state: 'connected', kind: 'wifi' }, cpuPercent: 2 }));
    await waitFor(() => expect(lastCard()!.chip).toEqual({ tone: 'warn', text: 'No internet', shield: false }), WAIT);
    expect(lastCard()!.subtitle).toMatch(/^Connected, no internet/);
  });

  it('hides shortly after the pointer leaves (not instantly), exactly once, without arguments', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    await user.unhover(networkEl()!);
    expect(hideCalls(), 'hide delay is 150 ms').toHaveLength(0);
    await waitFor(() => expect(hideCalls()).toHaveLength(1), WAIT);
    expect(hideCalls()[0]).toEqual({});
    await settleMs(400);
    expect(hideCalls()).toHaveLength(1);
  });

  it('re-entering the readout inside the hide delay cancels the hide', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    await user.unhover(networkEl()!);
    await settleMs(60);
    await user.hover(networkEl()!);
    await settleMs(500);
    expect(hideCalls()).toHaveLength(0);
    await user.unhover(networkEl()!);
    await waitFor(() => expect(hideCalls()).toHaveLength(1), WAIT);
  });

  it('the pointer entering the card inside the hide delay cancels the hide and the card stays open', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    await user.unhover(networkEl()!);
    await settleMs(60);
    await env.events.emit('network-card:hover', { state: 'enter' });
    await settleMs(450);
    expect(hideCalls(), 'the card is hovered: no hide').toHaveLength(0);
  });

  it('the pointer leaving the card starts the 150 ms hide (not instantly), exactly once', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    await user.unhover(networkEl()!);
    await settleMs(60);
    await env.events.emit('network-card:hover', { state: 'enter' });
    await settleMs(300);
    expect(hideCalls()).toHaveLength(0);
    await env.events.emit('network-card:hover', { state: 'leave' });
    expect(hideCalls(), 'hide delay: not instantly').toHaveLength(0);
    await settleMs(60);
    expect(hideCalls(), 'still inside the 150 ms delay').toHaveLength(0);
    await waitFor(() => expect(hideCalls()).toHaveLength(1), WAIT);
    expect(hideCalls()[0]).toEqual({});
    await settleMs(300);
    expect(hideCalls()).toHaveLength(1);
  });

  it('re-entering the readout after the card reported leave cancels that hide', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    await user.unhover(networkEl()!);
    await env.events.emit('network-card:hover', { state: 'enter' });
    await env.events.emit('network-card:hover', { state: 'leave' });
    await settleMs(60);
    await user.hover(networkEl()!);
    await settleMs(450);
    expect(hideCalls()).toHaveLength(0);
  });

  it('the pointer crossing the gap from the readout to the card keeps the card open (leave readout, enter card in time)', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    for (let round = 0; round < 3; round += 1) {
      await user.unhover(networkEl()!);
      await settleMs(40);
      await env.events.emit('network-card:hover', { state: 'enter' });
      await settleMs(40);
      await env.events.emit('network-card:hover', { state: 'leave' });
      await settleMs(40);
      await user.hover(networkEl()!);
    }
    await settleMs(400);
    expect(hideCalls()).toHaveLength(0);
  });

  it('Escape hides at once even while the pointer is inside the card', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    networkEl()!.focus();
    await waitFor(() => expect(showCalls().length).toBeGreaterThanOrEqual(1), WAIT);
    await env.events.emit('network-card:hover', { state: 'enter' });
    await user.keyboard('{Escape}');
    await waitFor(() => expect(hideCalls()).toHaveLength(1), { timeout: 100 });
  });

  it('hover reports are ignored while the card is closed or only pending: no show, no hide, no timers', async () => {
    await mountNetwork();
    await env.events.emit('network-card:hover', { state: 'enter' });
    await env.events.emit('network-card:hover', { state: 'leave' });
    await settleMs(400);
    expect(showCalls()).toHaveLength(0);
    expect(hideCalls()).toHaveLength(0);
    const user = userEvent.setup();
    await user.hover(networkEl()!);
    await settleMs(40);
    await env.events.emit('network-card:hover', { state: 'leave' });
    await env.events.emit('network-card:hover', { state: 'enter' });
    await waitFor(() => expect(showCalls().length).toBeGreaterThanOrEqual(1), WAIT);
    expect(hideCalls(), 'a stray report never cancelled or triggered anything while pending').toHaveLength(0);
  });

  it('malformed hover reports are ignored', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    await user.unhover(networkEl()!);
    for (const payload of [undefined, null, {}, { state: 'pin' }, { state: 3 }, 'enter']) await env.events.emit('network-card:hover', payload);
    await waitFor(() => expect(hideCalls()).toHaveLength(1), WAIT);
  });

  it('after a hide, card changes never re-show it and a later hover shows it again', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    await user.unhover(networkEl()!);
    await waitFor(() => expect(hideCalls()).toHaveLength(1), WAIT);
    const shownBefore = showCalls().length;
    env.ipc.on('get_network_details' as never, (async () => ethNetDetails()) as never);
    env.feed.publish('system-status', status({ network: { state: 'connected', kind: 'ethernet' } }));
    await waitFor(() => expect(detailCalls().length).toBeGreaterThanOrEqual(2));
    await settleMs(300);
    expect(showCalls()).toHaveLength(shownBefore);
    await user.hover(networkEl()!);
    await waitFor(() => expect(showCalls().length).toBeGreaterThan(shownBefore), WAIT);
    await waitFor(() => expect(lastCard()!.title).toBe('Ethernet 2'), WAIT);
  });

  it('a click (pointerdown, pointerup) on the readout neither hides, shows nor calls anything else', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    env.ipc.reset();
    await user.click(networkEl()!);
    await settleMs(120);
    expect(hideCalls()).toHaveLength(0);
    expect(env.commands().filter((command) => !['get_network_details', 'show_network_card'].includes(command))).toEqual([]);
  });

  it('a click while closed does not open the card', async () => {
    await mountNetwork();
    await fireEvent.pointerDown(networkEl()!);
    await fireEvent.click(networkEl()!);
    await settleMs(600);
    expect(showCalls()).toHaveLength(0);
  });

  it('keyboard: focus shows the card, Escape hides it and keeps focus on the readout', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    const readout = networkEl()!;
    expect(readout.getAttribute('tabindex')).toBe('0');
    expect(readout.getAttribute('role')).toBe('img');
    readout.focus();
    expect(document.activeElement).toBe(readout);
    await waitFor(() => expect(showCalls().length).toBeGreaterThanOrEqual(1), WAIT);
    await user.keyboard('{Escape}');
    await waitFor(() => expect(hideCalls()).toHaveLength(1), WAIT);
    expect(document.activeElement).toBe(readout);
    await settleMs(300);
    expect(hideCalls()).toHaveLength(1);
  });

  it('leaving focus (Tab away) hides the card', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    networkEl()!.focus();
    await waitFor(() => expect(showCalls().length).toBeGreaterThanOrEqual(1), WAIT);
    await user.tab();
    await waitFor(() => expect(hideCalls().length).toBeGreaterThanOrEqual(1), WAIT);
    expect(document.activeElement).not.toBe(networkEl());
  });

  it('the window losing focus hides an open card', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    window.dispatchEvent(new Event('blur'));
    await waitFor(() => expect(hideCalls().length).toBeGreaterThanOrEqual(1), WAIT);
  });

  it('turning the network widget off while open hides the card', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    env.uiState.seed('preferences', { topBarWidgets: { ...ALL_ON, network: false } });
    await waitFor(() => expect(networkEl()).toBeNull());
    await waitFor(() => expect(hideCalls().length).toBeGreaterThanOrEqual(1), WAIT);
  });

  it('the feed going bad while open (network null) hides the card', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    env.feed.fail('system-status', 'failed');
    await waitFor(() => expect(networkEl()).toBeNull());
    await waitFor(() => expect(hideCalls().length).toBeGreaterThanOrEqual(1), WAIT);
  });

  it('unmounting the bar while open hides the card', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    cleanup();
    await waitFor(() => expect(hideCalls().length).toBeGreaterThanOrEqual(1), WAIT);
  });

  it('network-card:closed from Rust resets to closed: no hide is sent, no more shows, and a new hover re-opens', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    await user.unhover(networkEl()!);
    await user.hover(networkEl()!);
    await env.events.emit('network-card:closed');
    const shown = showCalls().length;
    await settleMs(500);
    expect(hideCalls(), 'Rust already closed it').toHaveLength(0);
    env.feed.publish('system-status', status({ network: { state: 'connected', kind: 'ethernet' } }));
    await settleMs(300);
    expect(showCalls()).toHaveLength(shown);
    await user.unhover(networkEl()!);
    await settleMs(300);
    expect(hideCalls()).toHaveLength(0);
    await user.hover(networkEl()!);
    await waitFor(() => expect(showCalls().length).toBeGreaterThan(shown), WAIT);
  });

  it('a late network-card:closed while a re-entered hover is pending does not cancel the pending show', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await openCard(user);
    await user.unhover(networkEl()!);
    await waitFor(() => expect(hideCalls()).toHaveLength(1), WAIT);
    const shown = showCalls().length;
    // The user comes back while Rust's hide round trip is still in flight, then Rust's closed event arrives.
    await user.hover(networkEl()!);
    await env.events.emit('network-card:closed');
    await settleMs(90);
    expect(showCalls(), 'still inside the 180 ms rest').toHaveLength(shown);
    await waitFor(() => expect(showCalls().length).toBeGreaterThan(shown), WAIT);
    expect(hideCalls()).toHaveLength(1);
  });

  it('a failing show_network_card is logged, leaves the bar working, and later hovers can retry', async () => {
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    await mountNetwork();
    env.ipc.on('show_network_card' as never, (() => Promise.reject({ code: 'failed', message: 'no window' })) as never);
    const user = userEvent.setup();
    await user.hover(networkEl()!);
    await waitFor(() => expect(showCalls().length).toBeGreaterThanOrEqual(1), WAIT);
    await waitFor(() => expect(error).toHaveBeenCalled());
    expect(networkEl()).toBeTruthy();
    expect(screen.getByRole('button', { name: /^Open calendar/ })).toBeTruthy();
  });

  it('refreshes every 2 s while open (the card is re-sent with the new values) and stops reading once closed', async () => {
    let reads = 0;
    await mountNetwork(() => {
      reads += 1;
      const base = wifiNetDetails();
      return { ...base, primary: { ...base.primary, linkSpeedBps: reads <= 2 ? 866_000_000 : 433_000_000 } };
    });
    const user = userEvent.setup();
    await openCard(user);
    const readsWhenOpened = detailCalls().length;
    await waitFor(() => expect(lastCard()!.rows.find((row: { label: string }) => row.label === 'Link speed')?.value).toBe('433 Mbps'), { timeout: 7000 });
    expect(detailCalls().length).toBeGreaterThan(readsWhenOpened);
    await user.unhover(networkEl()!);
    await waitFor(() => expect(hideCalls()).toHaveLength(1), WAIT);
    const closedReads = detailCalls().length;
    const closedShows = showCalls().length;
    await settleMs(2400);
    expect(detailCalls().length, 'no polling while closed').toBe(closedReads);
    expect(showCalls().length).toBe(closedShows);
  }, 20000);

  it('a failing read sends a header-only card: no rows, no chip, no error text, no description link', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    env.ipc.on('get_network_details' as never, (async () => { throw new Error('GetAdaptersAddresses failed'); }) as never);
    env.ipc.on('show_network_card' as never, (() => undefined) as never);
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(detailCalls().length).toBeGreaterThanOrEqual(1));
    const user = userEvent.setup();
    await openCard(user, false);
    expect(lastCard()).toEqual({ kind: 'wifi', signalBars: null, title: 'Wi-Fi', subtitle: 'Connected', chip: null, rows: [] });
    expect(JSON.stringify(showCalls())).not.toMatch(/error|failed|undefined|NaN|loading/i);
    expect(networkEl()!.hasAttribute('aria-describedby')).toBe(false);
    expect(networkEl()!.getAttribute('aria-label')).toBe('Network connected, Wi-Fi');
  });

  it.each([
    ['undefined', undefined],
    ['null', null],
    ['an object missing fields', { connectivity: 'internet' }],
    ['a bad enum', wifiNetDetails({ connectivity: 'full' })],
    ['an array', []]
  ])('a malformed response (%s) is treated as no details', async (_name, response) => {
    env.ipc.on('get_network_details' as never, (async () => response) as never);
    env.ipc.on('show_network_card' as never, (() => undefined) as never);
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(detailCalls().length).toBeGreaterThanOrEqual(1));
    const user = userEvent.setup();
    await openCard(user, false);
    expect(lastCard()!.rows).toEqual([]);
    expect(lastCard()!.title).toBe('Wi-Fi');
    expect(networkEl()!.hasAttribute('aria-describedby')).toBe(false);
  });

  it('aria: the readout keeps role and label and is described by an in-bar description that holds the card text', async () => {
    await mountNetwork();
    await waitFor(() => expect(networkEl()!.getAttribute('aria-describedby')).toBeTruthy());
    const readout = networkEl()!;
    expect(readout.getAttribute('role')).toBe('img');
    expect(readout.getAttribute('aria-label')).toBe('Network connected, Wi-Fi');
    expect(readout.hasAttribute('aria-haspopup')).toBe(false);
    expect(readout.hasAttribute('aria-controls')).toBe(false);
    const description = document.getElementById(readout.getAttribute('aria-describedby')!)!;
    expect(description, 'the described element exists in the bar document').toBeTruthy();
    expect(description.closest('[aria-hidden="true"]')).toBeNull();
    expect(description.hasAttribute('hidden')).toBe(false);
    const text = description.textContent ?? '';
    for (const part of ['Home-5G', 'Connected', 'WPA3', 'Band / ch: 5 GHz · 44', 'DNS: 1.1.1.1, 8.8.8.8', 'Adapter: Intel(R) Wi-Fi 6 AX201 160MHz']) {
      expect(text, part).toContain(part);
    }
    expect(screen.queryByRole('button', { name: /^Network/ })).toBeNull();
    expect(showCalls(), 'describing the readout never opens the card').toHaveLength(0);
  });

  it('offline with details sends the offline card with the last network seen this session and both transports', async () => {
    await mountNetwork(wifiNetDetails());
    env.ipc.on('get_network_details' as never, (async () => offlineNetDetails()) as never);
    env.feed.publish('system-status', status({ network: { state: 'offline', kind: null } }));
    await waitFor(() => expect(networkEl()!.getAttribute('aria-label')).toBe('Network offline'));
    await waitFor(() => expect(detailCalls().length).toBeGreaterThanOrEqual(2));
    const user = userEvent.setup();
    await openCard(user);
    const card = lastCard()!;
    expect(card.kind).toBe('offline');
    expect(card.signalBars).toBeNull();
    expect(card.title).toBe('Offline');
    expect(card.subtitle).toBe('No connection');
    expect(card.chip).toBeNull();
    const rows = Object.fromEntries(card.rows.map((row: { label: string; value: string }) => [row.label, row.value]));
    expect(rows['Wi-Fi']).toBe('Not connected');
    expect(rows.Ethernet).toBe('No adapter');
    expect(rows['Last network']).toBe('Home-5G');
    expect(rows.Disconnected).toMatch(/^(< 1 m|\d+ m) ago$/);
  });

  it('offline from the very first frame has only the two transport rows (nothing observed)', async () => {
    await mountNetwork(offlineNetDetails(), status({ network: { state: 'offline', kind: null } }));
    const user = userEvent.setup();
    await openCard(user);
    expect(lastCard()!.rows.map((row: { label: string }) => row.label)).toEqual(['Wi-Fi', 'Ethernet']);
  });

  it('unknown state sends the Network / Status unknown header', async () => {
    await mountNetwork(offlineNetDetails(), status({ network: { state: 'unknown', kind: null } }));
    const user = userEvent.setup();
    await openCard(user, false);
    expect(lastCard()!.kind).toBe('unknown');
    expect(lastCard()!.title).toBe('Network');
    expect(lastCard()!.subtitle).toBe('Status unknown');
    expect(networkEl()!.getAttribute('aria-label')).toBe('Network status unknown');
  });

  it('a stale response that resolves after a newer one never reaches the card', async () => {
    let release: (value: unknown) => void = () => {};
    let call = 0;
    env.ipc.on('get_network_details' as never, ((): Promise<unknown> => {
      call += 1;
      if (call === 1) return new Promise((resolve) => { release = resolve; });
      return Promise.resolve(ethNetDetails());
    }) as never);
    env.ipc.on('show_network_card' as never, (() => undefined) as never);
    seed(ALL_ON);
    await mount();
    await waitFor(() => expect(call).toBe(1));
    env.feed.publish('system-status', status({ network: { state: 'connected', kind: 'ethernet' } }));
    await waitFor(() => expect(call).toBeGreaterThanOrEqual(2));
    release(wifiNetDetails());
    await settleMs(60);
    const user = userEvent.setup();
    await openCard(user);
    await waitFor(() => expect(lastCard()!.title).toBe('Ethernet 2'), WAIT);
    expect(JSON.stringify(showCalls())).not.toContain('Home-5G');
  });

  it('feed changes while open re-send the card for the new network without a new hover', async () => {
    let current: unknown = wifiNetDetails();
    await mountNetwork(() => current);
    const user = userEvent.setup();
    await openCard(user);
    expect(lastCard()!.title).toBe('Home-5G');
    current = ethNetDetails();
    env.feed.publish('system-status', status({ network: { state: 'connected', kind: 'ethernet' } }));
    await waitFor(() => expect(lastCard()!.title).toBe('Ethernet 2'), WAIT);
    expect(hideCalls()).toHaveLength(0);
  });

  it('battery tooltip is unaffected and never touches the card window', async () => {
    await mountNetwork();
    const user = userEvent.setup();
    await user.hover(batteryEl()!);
    await waitFor(() => expect(document.querySelectorAll('.top-bar-widget-tooltip[data-open]').length).toBeGreaterThan(0), WAIT);
    expect(showCalls()).toHaveLength(0);
  });
});
