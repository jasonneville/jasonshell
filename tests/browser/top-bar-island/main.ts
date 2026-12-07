import '../../../src/app.css';
import { emit } from '@tauri-apps/api/event';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import TopBar from '../../../src/components/TopBar.svelte';
import { defaultShellSettings } from '../../../src/lib/settings';
import { patchShellPreferences } from '../../../src/lib/shellPreferences';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// Island pill journey: the PRODUCTION TopBar behind the real @tauri-apps/api transport. Mocked: the Rust UI-state document
// (persisted in localStorage so a reload proves persistence), the state feeds (`media`, `system-status`, `island-glance`, pushed by the spec
// through `window.fixture`), `show_island_panel` / `hide_island_panel` / `media_control` (recorded; Rust's `island-panel:closed`
// event is emitted by `fixture.nativeClosed()` or by `hide_island_panel`, like the native window would). `?showFails=1` makes
// `show_island_panel` reject, `?controlFails=1` makes `media_control` reject. Real: layout, clicks, focus and the stylesheets.
const params = new URLSearchParams(location.search);
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';

const settings: any = defaultShellSettings();
settings.ui = { ...settings.ui, lockTopBarHeight: true, topBarHeightLogical: 32 };

const initialMedia = {
  session: {
    appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album', status: 'playing',
    canPlayPause: true, canNext: true, canPrevious: true
  }
};

let glance: Record<string, unknown> = {
  page: params.get('page') ?? 'media', units: 'metric', hasCity: params.get('noCity') !== '1',
  weather: params.get('noCity') === '1' ? null : { cityName: 'Seattle', tempC: 18, weatherCode: 3, isDay: true, fetchedAtMs: 1_700_000_000_000 }
};

const { feed, handle } = createBridgeFeed('top-bar', {
  settings: structuredClone(settings),
  'stack-pins': [],
  'taskbar-windows': { windows: [] },
  'taskbar-launchers': [],
  'speech-status': { status: 'idle', nonce: null },
  'quick-command-history': [],
  'system-status': {
    battery: { percent: 80, charging: false, onAc: false, saver: false, minutesRemaining: null },
    network: { state: 'connected', kind: 'wifi' }, cpuPercent: 12, memoryPercent: 63,
    disk: { root: 'C:\\', freePercent: 41, freeBytes: 128849018880 }
  },
  media: initialMedia,
  'island-glance': glance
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
    case 'show_island_panel':
      if (params.get('showFails') === '1') throw { code: 'failed', message: 'no window' };
      return undefined;
    // Rust writes the shared page and the island-glance feed echoes it (`?glanceEcho=0` simulates a slow Rust).
    case 'set_island_page':
      glance = { ...glance, page: payload.page };
      if (params.get('glanceEcho') !== '0') feed.publish('island-glance', glance);
      return 1;
    case 'hide_island_panel': void emit('island-panel:closed'); return undefined;
    case 'media_control':
      if (params.get('controlFails') === '1') throw { code: 'unavailable', message: 'no session' };
      return undefined;
    default: return undefined;
  }
}, { shouldMockEvents: true });

uiState().start();

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  ledger,
  calls: (command: string) => ledger.filter((entry) => entry.command === command),
  /** Rust pins changed: the `stack-pins` feed carries `[{ id, name, path }]`. */
  publishPins: (pins: unknown) => feed.publish('stack-pins', pins),
  publishMedia: (payload: unknown) => feed.publish('media', payload),
  publishStatus: (payload: unknown) => feed.publish('system-status', payload),
  publishGlance: (payload: unknown) => { glance = payload as Record<string, unknown>; feed.publish('island-glance', payload); },
  failMedia: (code: 'unavailable' | 'too_large' | 'failed' | null) => feed.fail('media', code),
  subscribers: (topic: string) => feed.subscribers(topic).length,
  subscribeCalls: (topic: string) => feed.subscribeCalls.filter((call) => call.topic === topic).length,
  /** Mirrors Rust closing the panel window (focus loss, Escape in the panel): the bar hears `island-panel:closed`. */
  nativeClosed: () => emit('island-panel:closed'),
  /** The Settings page path: change the switch through the preferences lane. */
  setMediaWidget: (value: boolean) => patchShellPreferences({ mediaWidget: value } as never),
  setStatusWidgets: (widgets: Record<string, boolean>) => patchShellPreferences({ topBarWidgets: widgets } as never)
};

mount(TopBar, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
document.documentElement.dataset.ready = 'true';
