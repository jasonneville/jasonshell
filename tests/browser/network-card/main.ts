import '../../../src/app.css';
import { emit } from '@tauri-apps/api/event';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import NetworkCardSurface from '../../../src/components/NetworkCardSurface.svelte';

// Network card journey: the PRODUCTION NetworkCardSurface behind the real @tauri-apps/api transport, as window `network-card`
// (a 316x320 logical, transparent, click-through window in the real shell: the spec uses a 316x320 viewport). The top bar owns
// the data; the spec plays its part through `window.fixture.show(card)` (= `network-card:open { card }`) and
// `window.fixture.closed()` (= `network-card:closed`). Every command is recorded in `fixture.ledger`: the card must call none
// except the readiness handshake. `?theme=<id>` selects the theme.
const params = new URLSearchParams(location.search);
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';

const ledger: Array<{ command: string; args: unknown }> = [];
mockWindows('network-card');
mockIPC((command, args) => {
  ledger.push({ command, args: structuredClone((args ?? {}) as Record<string, unknown>) });
  return undefined;
}, { shouldMockEvents: true });

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  ledger,
  show: (card: unknown) => emit('network-card:open', { card }),
  /** The raw event payload, exactly as Rust emits it (`{ card }`); the spec feeds the shared fixture through here. */
  open: (payload: unknown) => emit('network-card:open', payload),
  closed: () => emit('network-card:closed')
};

mount(NetworkCardSurface, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
document.documentElement.dataset.ready = 'true';
