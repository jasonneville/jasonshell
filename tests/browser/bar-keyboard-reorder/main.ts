import '../../../src/app.css';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import TopBar from '../../../src/components/TopBar.svelte';
import BottomBar from '../../../src/components/BottomBar.svelte';
import { defaultShellSettings } from '../../../src/lib/settings';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// VIS-13 / VIS-17 journeys: the PRODUCTION TopBar or BottomBar (?surface=top|bottom) behind the real @tauri-apps/api transport.
// Mocked: the Rust UI-state document (shared stand-in, persisted in localStorage so a reload proves persistence), the state
// feeds and the pin reorder command. Real: keyboard events, focus, layout and the production stylesheets.
const params = new URLSearchParams(location.search);
const surface = params.get('surface') === 'bottom' ? 'bottom' : 'top';
const label = surface === 'bottom' ? 'bottom-bar' : 'top-bar';
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';

const settings: any = defaultShellSettings();
settings.ui = { ...settings.ui, lockTopBarHeight: true, lockBottomBarHeight: true, topBarHeightLogical: 32, bottomBarHeightLogical: 40 };
const icon = 'http://icon.localhost/00000000000000000000000000000000';
const task = (hwnd: string, processName: string, isActive = false) => ({
  hwnd, title: `Doc ${processName}`, processName, processId: 100 + Number(hwnd), iconUrl: icon, isActive, isMinimized: false,
  activityState: 'idle', attentionState: 'idle', toastCount: 0
});
let pins = ['alpha', 'beta', 'gamma'].map((name) => ({ id: `pin-${name}`, name: name[0].toUpperCase() + name.slice(1), path: `C:\\work\\${name}` }));
const windows = [task('1', 'Alpha'), task('2', 'Beta', true), task('3', 'Gamma')];

const { feed, handle } = createBridgeFeed(label, {
  settings: structuredClone(settings),
  'stack-pins': pins,
  'taskbar-windows': { windows },
  'taskbar-launchers': [],
  'speech-status': { status: 'idle', nonce: null },
  'quick-command-history': []
}, {});

const ledger: Array<{ command: string; args: unknown }> = [];
mockWindows(label);
mockIPC((command, args) => {
  const payload = (args ?? {}) as Record<string, any>;
  if (!['subscribe_state', 'ack_state', 'unsubscribe_state'].includes(command)) ledger.push({ command, args: structuredClone(payload) });
  const handled = handle(command, payload);
  if (handled !== NOT_HANDLED) return handled;
  switch (command) {
    case 'reorder_pinned_stack_folders': {
      const byPath = new Map(pins.map((pin) => [pin.path, pin]));
      pins = (payload.orderedPaths as string[]).map((path) => byPath.get(path)!).filter(Boolean);
      feed.publish('stack-pins', structuredClone(pins));
      return structuredClone(pins);
    }
    case 'resize_shell_bar': return payload.request;
    case 'allocate_task_preview_request_id': return 1;
    case 'toggle_stack_popup': return true;
    default: return undefined;
  }
}, { shouldMockEvents: true });

// App.svelte makes every window follow the Rust UI-state document; the fixture does the same.
uiState().start();

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  ledger,
  feed,
  calls: (command: string) => ledger.filter((entry) => entry.command === command),
  /** What the (mock) Rust document holds for an order section. */
  stored: (section: string) => {
    try { return JSON.parse(localStorage.getItem('__mock_rust_ui_state_v1') ?? 'null')?.sections?.[section]?.value ?? null; } catch { return null; }
  },
};

mount(surface === 'bottom' ? BottomBar : TopBar, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
document.documentElement.dataset.ready = 'true';
