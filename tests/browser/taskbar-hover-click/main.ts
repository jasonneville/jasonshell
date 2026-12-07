import '../../../src/app.css';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import BottomBar from '../../../src/components/BottomBar.svelte';
import { defaultShellSettings } from '../../../src/lib/settings';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// Taskbar hover/click UX journeys (docs/audits/2026-12-04-taskbar-hover-click-ux-audit.md): the PRODUCTION BottomBar behind the
// real @tauri-apps/api transport in real Chromium. Mocked: the window list feed and every native command. Every command
// call is stamped with performance.now() so a spec can measure hover delays and activation ordering with real timers.
// ?activateDelay=<ms> holds activate_task_window open that long (a slow restore), so the optimistic state is observable.
const params = new URLSearchParams(location.search);
const activateDelay = Number(params.get('activateDelay') ?? 0);
const label = 'bottom-bar';
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';

const settings: any = defaultShellSettings();
settings.ui = { ...settings.ui, lockBottomBarHeight: true, bottomBarHeightLogical: 40 };
const icon = 'http://icon.localhost/00000000000000000000000000000000';
const task = (hwnd: string, processName: string, isActive = false) => ({
  hwnd, title: `Doc ${processName}`, processName, processId: 100 + Number(hwnd), iconUrl: icon, isActive, isMinimized: false,
  activityState: 'idle', attentionState: 'idle', toastCount: 0
});
const windows = [task('1', 'Alpha'), task('2', 'Beta', true), task('3', 'Gamma')];
const { feed, handle } = createBridgeFeed(label, {
  settings: structuredClone(settings),
  'taskbar-windows': { windows },
  'taskbar-launchers': [],
  'speech-status': { status: 'idle', nonce: null },
  'quick-command-history': []
}, {});

const ledger: Array<{ command: string; args: unknown; t: number }> = [];
const resolvedActivations: string[] = [];
let previewId = 0;
mockWindows(label);
mockIPC(async (command, args) => {
  const payload = (args ?? {}) as Record<string, any>;
  if (!['subscribe_state', 'ack_state', 'unsubscribe_state'].includes(command)) ledger.push({ command, args: structuredClone(payload), t: performance.now() });
  const handled = handle(command, payload);
  if (handled !== NOT_HANDLED) return handled;
  switch (command) {
    case 'resize_shell_bar': return payload.request;
    case 'allocate_task_preview_request_id': return ++previewId;
    case 'show_task_window_preview': return payload.request?.requestId ?? ++previewId;
    case 'activate_task_window':
      if (activateDelay > 0) await new Promise((resolve) => setTimeout(resolve, activateDelay));
      resolvedActivations.push(payload.hwnd);
      return undefined;
    default: return undefined;
  }
}, { shouldMockEvents: true });
uiState().start();

(window as unknown as Record<string, unknown>).fixture = {
  ledger,
  resolvedActivations,
  calls: (command: string) => ledger.filter((entry) => entry.command === command),
  feed
};

mount(BottomBar, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
document.documentElement.dataset.ready = 'true';
