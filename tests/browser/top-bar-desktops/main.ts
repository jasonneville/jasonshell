import '../../../src/app.css';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import TopBar from '../../../src/components/TopBar.svelte';
import { defaultShellSettings } from '../../../src/lib/settings';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// PRD-24 journey: the PRODUCTION TopBar behind the real @tauri-apps/api transport. Mocked: Rust's UI-state document,
// the state feeds and the `virtual-desktops` frames, which the spec pushes through `window.fixture.publish`. Real:
// layout, focus, clicks and the production stylesheets.
const params = new URLSearchParams(location.search);
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';

const settings: any = defaultShellSettings();
settings.ui = { ...settings.ui, lockTopBarHeight: true, topBarHeightLogical: 32 };

const desktops = (names: string[], current: number | null) => ({
  count: names.length,
  currentIndex: current,
  currentName: current == null ? null : names[current - 1],
  desktops: names.map((name, i) => ({ id: `{0000000${i + 1}-0000-0000-0000-000000000000}`, index: i + 1, name }))
});
const initial = params.get('start') === 'single' ? desktops(['Desktop 1'], 1) : desktops(['Desktop 1', 'Work', 'Desktop 3'], 2);

const { feed, handle } = createBridgeFeed('top-bar', {
  settings: structuredClone(settings),
  'stack-pins': [],
  'taskbar-windows': { windows: [] },
  'taskbar-launchers': [],
  'speech-status': { status: 'idle', nonce: null },
  'quick-command-history': [],
  'system-status': { battery: null, network: { state: 'connected', kind: 'wifi' }, cpuPercent: 12, memoryPercent: 63, disk: null },
  'virtual-desktops': initial
}, {});

const ledger: Array<{ command: string; args: unknown }> = [];
mockWindows('top-bar');
mockIPC((command, args) => {
  const payload = (args ?? {}) as Record<string, any>;
  if (!['subscribe_state', 'ack_state', 'unsubscribe_state'].includes(command)) ledger.push({ command, args: structuredClone(payload) });
  const handled = handle(command, payload);
  if (handled !== NOT_HANDLED) return handled;
  switch (command) {
    case 'resize_shell_bar': return payload.request;
    case 'toggle_stack_popup': return true;
    default: return undefined;
  }
}, { shouldMockEvents: true });

uiState().start();

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  ledger,
  calls: (command: string) => ledger.filter((entry) => entry.command === command),
  publish: (payload: unknown) => feed.publish('virtual-desktops', payload),
  desktops,
  subscribers: () => feed.subscribers('virtual-desktops').length
};

mount(TopBar, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
document.documentElement.dataset.ready = 'true';
