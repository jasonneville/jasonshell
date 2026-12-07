import '../../../src/app.css';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import BottomBar from '../../../src/components/BottomBar.svelte';
import { defaultShellSettings } from '../../../src/lib/settings';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// PRD-25 journey: the PRODUCTION BottomBar as the secondary-monitor strip (`variant: 'secondary'`, window label
// `secondary-bar-1`) behind the real @tauri-apps/api transport. Rust injects `window.__JASONSHELL_MONITOR_KEY__`; the
// fixture does the same from `?key=`. Mocked: Rust's feeds and the task commands. Real: layout, clock, production CSS.
const params = new URLSearchParams(location.search);
// ?activateDelay=<ms> holds activate_task_window open, so the in-flight (busy) tile state is observable.
const activateDelay = Number(params.get('activateDelay') ?? 0);
const KEY = params.get('key') ?? '\\\\.\\DISPLAY2';
(window as unknown as Record<string, unknown>).__JASONSHELL_MONITOR_KEY__ = KEY;
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';

const settings: any = defaultShellSettings();
settings.ui = { ...settings.ui, lockBottomBarHeight: true, bottomBarHeightLogical: 40, secondaryMonitorBars: true };
const icon = 'http://icon.localhost/00000000000000000000000000000000';
const task = (hwnd: string, processName: string, monitorKey: string, isActive = false) => ({
  hwnd, title: `Doc ${processName}`, processName, processId: 100 + Number(hwnd), iconUrl: icon, isActive, isMinimized: false,
  activityState: 'idle', attentionState: 'idle', toastCount: 0, monitorKey
});
const windows = [
  task('1', 'Alpha', '\\\\.\\DISPLAY2'), task('2', 'Beta', '\\\\.\\DISPLAY1', true), task('3', 'Gamma', '\\\\.\\DISPLAY2'), task('4', 'Delta', '')
];

const { feed, handle } = createBridgeFeed('secondary-bar-1', {
  settings: structuredClone(settings),
  'taskbar-windows': { windows }
}, {});

const ledger: Array<{ command: string; args: unknown }> = [];
mockWindows('secondary-bar-1');
mockIPC(async (command, args) => {
  const payload = (args ?? {}) as Record<string, any>;
  if (!['subscribe_state', 'ack_state', 'unsubscribe_state'].includes(command)) ledger.push({ command, args: structuredClone(payload) });
  const handled = handle(command, payload);
  if (handled !== NOT_HANDLED) return handled;
  if (command === 'activate_task_window' && activateDelay > 0) await new Promise((resolve) => setTimeout(resolve, activateDelay));
  return undefined;
}, { shouldMockEvents: true });

uiState().start();

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  key: KEY,
  ledger,
  calls: (command: string) => ledger.filter((entry) => entry.command === command),
  publish: (next: unknown[]) => feed.publish('taskbar-windows', { windows: next }),
  task
};

mount(BottomBar, { target: document.querySelector<HTMLElement>('#surface')!, props: { variant: 'secondary' } });
await new Promise((resolve) => setTimeout(resolve, 60));
document.documentElement.dataset.ready = 'true';
