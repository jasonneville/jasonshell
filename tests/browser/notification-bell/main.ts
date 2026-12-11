import '../../../src/app.css';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import TopBar from '../../../src/components/TopBar.svelte';
import { defaultShellSettings } from '../../../src/lib/settings';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// Concept A1 journey: the PRODUCTION TopBar (so the real `.top-bar .top-bar-notification-bell` stylesheet applies) behind the
// real @tauri-apps/api transport, as window `top-bar`. Mocked: the state feeds (`notification-center` is driven through
// `window.fixture.publish`) and every command (recorded in `fixture.ledger`). `?unread=N`, `?dnd=1` seed the first frame.
const params = new URLSearchParams(location.search);
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';

const settings: any = defaultShellSettings();
settings.ui = { ...settings.ui, lockTopBarHeight: true, topBarHeightLogical: Number(params.get('barHeight') ?? '32') };

const frame = (unreadCount: number, doNotDisturb = false) => ({
  access: 'granted',
  entries: [{ id: 'win:Teams:1', source: 'windows', appName: 'Teams', title: 'Lunch?', body: '', arrivedAtMs: Date.now(), iconUrl: '' }],
  unreadCount,
  doNotDisturb,
  focusAssist: 'off'
});

const { feed, handle } = createBridgeFeed('top-bar', {
  settings: structuredClone(settings),
  'stack-pins': [],
  'taskbar-windows': { windows: [] },
  'taskbar-launchers': [],
  'speech-status': { status: 'idle', nonce: null },
  'quick-command-history': [],
  'notification-center': frame(Number(params.get('unread') ?? '3'), params.get('dnd') === '1')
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
    default: return undefined;
  }
}, { shouldMockEvents: true });

uiState().start();

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  ledger,
  calls: (command: string) => ledger.filter((entry) => entry.command === command),
  publish: (unreadCount: number, doNotDisturb = false) => feed.publish('notification-center', frame(unreadCount, doNotDisturb)),
  subscribers: () => feed.subscribers('notification-center').length,
  // Native announces a flyout closed (blur dismissal) to this window: the launcher-press race journey.
  emitNative: (event: string) => emit(event)
};

mount(TopBar, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
document.documentElement.dataset.ready = 'true';
