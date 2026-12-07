import '../../../src/app.css';
import { emit } from '@tauri-apps/api/event';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import IslandPanelSurface from '../../../src/components/IslandPanelSurface.svelte';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// Island panel journey: the PRODUCTION IslandPanelSurface behind the real @tauri-apps/api transport, as window `island-panel`.
// Mocked: the `media` and `system-status` feeds (frames pushed by the spec through `window.fixture`) and every command (recorded
// in `fixture.ledger`). `?empty=1` starts with no session, `?cpu=<n|null>` / `?mem=<n|null>` seed the metrics, `?controlFails=1`
// makes `media_control` reject. D1 duotone: `?art=1` adds an app icon, art URL and palette to the session (`&pal=white` seeds a
// white-cover palette for the contrast stress), `?icon=1` only the app icon, `?paused=1` starts paused. The `audio-peak` feed is
// pushed through `fixture.publishPeak(n)` / failed through `fixture.failPeak(code)`; the spec routes `http://icon.localhost/*`
// (art and icon URLs) to placeholder images. Real: layout, focus, clicks, keyboard and the production stylesheets.
const params = new URLSearchParams(location.search);
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';
const metric = (name: string, fallback: number | null) => {
  const raw = params.get(name);
  if (raw === null) return fallback;
  return raw === 'null' ? null : Number(raw);
};

const ICON_URL = `http://icon.localhost/${'a'.repeat(32)}`;
const ART_URL = `http://icon.localhost/${'0123456789abcdef'.repeat(2)}`;
const withArt = params.get('art') === '1';
const withIcon = withArt || params.get('icon') === '1';
const palette = params.get('pal') === 'white'
  ? { dominant: '#ffffff', secondary: '#e6e6e6' }
  : { dominant: '#e8553a', secondary: '#1a3c8f' };
const session = (over: Record<string, unknown> = {}) => ({
  appName: 'Spotify', title: 'Song', artist: 'Artist', album: 'Album',
  status: params.get('paused') === '1' ? 'paused' : 'playing',
  canPlayPause: true, canNext: true, canPrevious: true,
  appIconUrl: withIcon ? ICON_URL : '', artUrl: withArt ? ART_URL : '', artPalette: withArt ? palette : null, ...over
});
const status = () => ({
  battery: null, network: { state: 'connected', kind: 'wifi' },
  cpuPercent: metric('cpu', 23), memoryPercent: metric('mem', 41), disk: null
});

const { feed, handle } = createBridgeFeed('island-panel', {
  media: { session: params.get('empty') === '1' ? null : session() },
  'system-status': status()
}, {});

const ledger: Array<{ command: string; args: unknown }> = [];
mockWindows('island-panel');
mockIPC((command, args) => {
  const payload = (args ?? {}) as Record<string, any>;
  if (!['subscribe_state', 'ack_state', 'unsubscribe_state'].includes(command)) ledger.push({ command, args: structuredClone(payload) });
  const handled = handle(command, payload);
  if (handled !== NOT_HANDLED) return handled;
  switch (command) {
    case 'media_control':
      if (params.get('controlFails') === '1') throw { code: 'unavailable', message: 'no session' };
      return undefined;
    case 'hide_island_panel': return undefined;
    default: return undefined;
  }
}, { shouldMockEvents: true });

uiState().start();

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  ledger,
  calls: (command: string) => ledger.filter((entry) => entry.command === command),
  publishMedia: (payload: unknown) => feed.publish('media', payload),
  publishStatus: (payload: unknown) => feed.publish('system-status', payload),
  failMedia: (code: 'unavailable' | 'too_large' | 'failed' | null) => feed.fail('media', code),
  /** The `audio-peak` feed: one linear peak per frame (what Rust sends at ~30 Hz while held). */
  publishPeak: (peak: unknown) => feed.publish('audio-peak', { peak }),
  failPeak: (code: 'unavailable' | 'too_large' | 'failed' | null) => feed.fail('audio-peak', code),
  subscribers: (topic: string) => feed.subscribers(topic).length,
  /** Mirrors Rust showing / hiding the window. */
  open: () => emit('island-panel:open'),
  closed: () => emit('island-panel:closed')
};

mount(IslandPanelSurface, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
await emit('island-panel:open');
document.documentElement.dataset.ready = 'true';
