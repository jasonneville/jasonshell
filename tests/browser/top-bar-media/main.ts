import '../../../src/app.css';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import TopBar from '../../../src/components/TopBar.svelte';
import { defaultShellSettings } from '../../../src/lib/settings';
import { patchShellPreferences } from '../../../src/lib/shellPreferences';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// PRD-33 journey: the PRODUCTION TopBar behind the real @tauri-apps/api transport. Mocked: the Rust UI-state document
// (persisted in localStorage so a reload proves persistence), the state feeds, the `media` frames (pushed by the spec
// through `window.fixture.publish`) and `media_control` (recorded; `?controlFails=1` makes it reject like Rust
// `unavailable`). Real: layout, clicks, focus and the production stylesheets.
const params = new URLSearchParams(location.search);
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';
const controlFails = params.get('controlFails') === '1';

const settings: any = defaultShellSettings();
settings.ui = { ...settings.ui, lockTopBarHeight: true, topBarHeightLogical: 32 };

const initialMedia = {
  session: {
    appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
    canPlayPause: true, canNext: true, canPrevious: true
  }
};

const { feed, handle } = createBridgeFeed('top-bar', {
  settings: structuredClone(settings),
  'stack-pins': [],
  'taskbar-windows': { windows: [] },
  'taskbar-launchers': [],
  'speech-status': { status: 'idle', nonce: null },
  'quick-command-history': [],
  'system-status': {
    battery: null, network: { state: 'connected', kind: 'wifi' }, cpuPercent: 12, memoryPercent: 63, disk: null
  },
  media: initialMedia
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
    case 'media_control':
      if (controlFails) throw { code: 'unavailable', message: 'no session' };
      return undefined;
    default: return undefined;
  }
}, { shouldMockEvents: true });

uiState().start();

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  ledger,
  calls: (command: string) => ledger.filter((entry) => entry.command === command),
  publish: (payload: unknown) => feed.publish('media', payload),
  fail: (code: 'unavailable' | 'too_large' | 'failed' | null) => feed.fail('media', code),
  subscribers: () => feed.subscribers('media').length,
  subscribeCalls: () => feed.subscribeCalls.filter((call) => call.topic === 'media').length,
  /** The Settings page path: change the switch through the preferences lane. */
  setMediaWidget: (value: boolean) => patchShellPreferences({ mediaWidget: value } as never),
  setStatusWidgets: (widgets: Record<string, boolean>) => patchShellPreferences({ topBarWidgets: widgets } as never),
};

mount(TopBar, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
document.documentElement.dataset.ready = 'true';
