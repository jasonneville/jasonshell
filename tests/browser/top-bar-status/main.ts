import '../../../src/app.css';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import TopBar from '../../../src/components/TopBar.svelte';
import { defaultShellSettings } from '../../../src/lib/settings';
import { patchShellPreferences } from '../../../src/lib/shellPreferences';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// PRD-34 journey: the PRODUCTION TopBar behind the real @tauri-apps/api transport. Mocked: the Rust UI-state document
// (persisted in localStorage so a reload proves persistence), the state feeds, and the `system-status` frames, which
// the spec pushes through `window.fixture.publish`. Real: layout, clicks, focus and the production stylesheets.
const params = new URLSearchParams(location.search);
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';

const settings: any = defaultShellSettings();
settings.ui = { ...settings.ui, lockTopBarHeight: true, topBarHeightLogical: 32 };

const initialStatus = {
  battery: { percent: 80, charging: false, onAc: false, saver: false, minutesRemaining: null },
  network: { state: 'connected', kind: 'wifi' },
  cpuPercent: 12,
  memoryPercent: 63,
  disk: { root: 'C:\\', freePercent: 41, freeBytes: 128849018880 }
};

const { feed, handle } = createBridgeFeed('top-bar', {
  settings: structuredClone(settings),
  'stack-pins': [],
  'taskbar-windows': { windows: [] },
  'taskbar-launchers': [],
  'speech-status': { status: 'idle', nonce: null },
  'quick-command-history': [],
  'system-status': initialStatus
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
    case 'show_process_manager': return undefined;
    default: return undefined;
  }
}, { shouldMockEvents: true });

uiState().start();

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  ledger,
  calls: (command: string) => ledger.filter((entry) => entry.command === command),
  publish: (payload: unknown) => feed.publish('system-status', payload),
  fail: (code: 'unavailable' | 'too_large' | 'failed' | null) => feed.fail('system-status', code),
  subscribers: () => feed.subscribers('system-status').length,
  subscribeCalls: () => feed.subscribeCalls.filter((call) => call.topic === 'system-status').length,
  /** The Settings page path: change the widget switches through the preferences lane. */
  setWidgets: (widgets: Record<string, boolean>) => patchShellPreferences({ topBarWidgets: widgets } as never),
  /** The island pill also holds the `system-status` subscription while this preference is on. */
  setMediaWidget: (value: boolean) => patchShellPreferences({ mediaWidget: value } as never),
};

mount(TopBar, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
document.documentElement.dataset.ready = 'true';
