// Top-bar status widgets (PRD-34: battery, network, disk): which widgets are on, the latest valid `system-status` snapshot, and the
// feed subscription. The feed is held only while at least one widget is enabled, so turning every widget off
// costs nothing in Rust (the topic polls only while subscribed). Presentation lives in TopBarStatusWidgets.svelte.
import { stateFeed } from '../../lib/stateFeed.svelte';
import { getInitialShellPreferences, type TopBarWidgetKey, type TopBarWidgetsPreference } from '../../lib/shellPreferences';
import { fetchNetworkDetails, parseNetworkDetails, parseSystemStatus, type Network, type NetworkDetails, type ObservedNetwork, type SystemStatus } from './systemStatus';
import { followConfirmedPreferences } from './topBarWidgetPreferences';
import { NETWORK_CARD_HIDE_DELAY_MS, NETWORK_CARD_SHOW_DELAY_MS } from './networkCardTiming';
import { IPC_COMMANDS } from '../../ipc/commands';
import { invoke } from '../../ipc/invoke';
import type { NetworkCardModel } from './systemStatus';

export { NETWORK_CARD_HIDE_DELAY_MS, NETWORK_CARD_SHOW_DELAY_MS };

/**
 * The flags that still render a chip. `cpu` and `memory` stay in the saved preference for back-compat, but those
 * metrics moved into the island pill (which holds the feed itself while it is on).
 */
export const STATUS_CHIP_KEYS: readonly TopBarWidgetKey[] = ['battery', 'network', 'disk'];

/** How often the network card re-reads details while it is open (link speed and signal drift). */
export const NETWORK_DETAILS_REFRESH_MS = 2000;

/** What the top bar sends to `show_network_card`: the readout's place in the bar and the finished card model. */
export interface NetworkCardRequest {
  anchorLeft: number;
  anchorWidth: number;
  card: NetworkCardModel;
}

export type NetworkCardHoverState = 'closed' | 'pending' | 'open';

/**
 * Drives the native `network-card` window from the readout: closed -> pending (pointer rests or focus lands, 400 ms)
 * -> open (`show_network_card`). While open, `sync()` re-sends the card (the update path). The pointer may cross into
 * the card window (it reports enter/leave); leaving the readout or the card hides 150 ms later unless the pointer
 * comes back to either; Escape, blur, window blur, the widget going away and unmount hide at once.
 * A hide never goes out unless the card was shown; `network-card:closed` (Rust already hid it) just resets. The state
 * flips to closed before the hide is sent, so nothing re-shows in between. Pointer presses do nothing.
 */
export class NetworkCardHover {
  state = $state<NetworkCardHoverState>('closed');
  readonly #request: () => NetworkCardRequest | null;
  #showTimer: ReturnType<typeof setTimeout> | undefined;
  #hideTimer: ReturnType<typeof setTimeout> | undefined;
  /** The last request sent while open, so an unchanged refresh is not re-sent. */
  #sent: string | null = null;

  constructor(request: () => NetworkCardRequest | null) {
    this.#request = request;
  }

  /** The pointer arrived on the readout (or focus did): cancel a pending hide, and start the show delay if closed. */
  enter(): void {
    this.#clearHide();
    if (this.state !== 'closed') return;
    this.state = 'pending';
    this.#showTimer = setTimeout(() => {
      this.#showTimer = undefined;
      if (this.state !== 'pending') return;
      // The owner re-sends on every change while open (`sync`), including this first one.
      this.state = 'open';
    }, NETWORK_CARD_SHOW_DELAY_MS);
  }

  /** The pointer left the readout: a pending show is dropped; an open card hides after the hide delay. */
  leave(): void {
    if (this.state === 'pending') {
      this.#reset();
      return;
    }
    if (this.state !== 'open' || this.#hideTimer !== undefined) return;
    this.#hideTimer = setTimeout(() => {
      this.#hideTimer = undefined;
      this.hide();
    }, NETWORK_CARD_HIDE_DELAY_MS);
  }

  /**
   * The card window reported the pointer (`network-card:hover`, relayed by Rust). `enter` keeps an open card open
   * (cancels a pending hide); `leave` starts the same delayed hide as leaving the readout. Ignored unless open.
   */
  cardHover(state: 'enter' | 'leave'): void {
    if (this.state !== 'open') return;
    if (state === 'enter') this.#clearHide();
    else this.leave();
  }

  /** Hide at once (Escape, blur, window blur, widget gone, unmount). Sends `hide_network_card` only if shown. */
  hide(): void {
    const wasOpen = this.state === 'open';
    this.#reset();
    if (!wasOpen) return;
    void invoke(IPC_COMMANDS.hideNetworkCard).catch((error) => console.error('Network card: hide failed', error));
  }

  /**
   * Rust hid the card itself (`network-card:closed`): back to closed without sending anything. A pending show (the
   * pointer came back during the hide round trip) is a new request, not the closed card, so it keeps its timer.
   */
  closedByRust(): void {
    if (this.state === 'pending') return;
    this.#reset();
  }

  /** While open, send the current card (the first show and every change after it). */
  sync(): void {
    if (this.state !== 'open') return;
    const request = this.#request();
    if (request === null) return;
    const key = JSON.stringify(request);
    if (key === this.#sent) return;
    this.#sent = key;
    void invoke(IPC_COMMANDS.showNetworkCard, { request }).catch((error) => {
      console.error('Network card: show failed', error);
      // Let a later hover or focus try again.
      if (this.state === 'open') this.#reset();
    });
  }

  #clearHide(): void {
    clearTimeout(this.#hideTimer);
    this.#hideTimer = undefined;
  }

  #reset(): void {
    clearTimeout(this.#showTimer);
    this.#showTimer = undefined;
    this.#clearHide();
    this.#sent = null;
    this.state = 'closed';
  }
}


/**
 * The network card's data: `get_network_details` read once per feed {state, kind} change and every 2 s while the
 * card is open, plus the transitions observed from the feed. Each feed change starts a new epoch; a response from
 * an older epoch, or older than one already applied, is dropped. Failed or malformed reads leave `details` null,
 * so the card falls back to its header. No DOM here: TopBarStatusWidgets.svelte renders it.
 */
export class NetworkDetailsController {
  details = $state.raw<NetworkDetails | null>(null);
  /** The clock the observed durations are measured against; advanced on every feed change and refresh. */
  now = $state(Date.now());
  #connectedAt = $state<number | null>(null);
  #disconnectedAt = $state<number | null>(null);
  #lastName = $state<string | null>(null);
  #network: Network | null = null;
  #epoch = 0;
  #issued = 0;
  #applied = 0;

  readonly observed: ObservedNetwork = $derived({
    connectedForMs: this.#connectedAt === null ? null : Math.max(0, this.now - this.#connectedAt),
    disconnectedForMs: this.#disconnectedAt === null ? null : Math.max(0, this.now - this.#disconnectedAt),
    lastName: this.#lastName
  });

  /** The feed's network {state, kind} changed (or was first seen): note the transition, drop old details, re-read. */
  networkChanged(network: Network): void {
    const previous = this.#network;
    const now = Date.now();
    this.now = now;
    if (previous !== null) {
      if (network.state === 'connected') this.#connectedAt = now;
      else this.#connectedAt = null;
      if (network.state === 'offline' && previous.state !== 'offline') this.#disconnectedAt = now;
      else if (network.state !== 'offline') this.#disconnectedAt = null;
    }
    this.#network = network;
    this.#epoch += 1;
    this.details = null;
    void this.read();
  }

  /** While the card is open: read now, then every 2 s. Returns the stop function. */
  refreshWhileOpen(): () => void {
    void this.read();
    const timer = setInterval(() => void this.read(), NETWORK_DETAILS_REFRESH_MS);
    return () => clearInterval(timer);
  }

  async read(): Promise<void> {
    const epoch = this.#epoch;
    const sequence = ++this.#issued;
    let details: NetworkDetails | null;
    try {
      details = parseNetworkDetails(await fetchNetworkDetails());
    } catch {
      details = null;
    }
    if (epoch !== this.#epoch || sequence < this.#applied) return;
    this.#applied = sequence;
    this.now = Date.now();
    this.details = details;
    const primary = details?.primary ?? null;
    if (primary !== null && this.#network?.state === 'connected') this.#lastName = primary.wifi?.ssid ?? primary.name ?? this.#lastName;
  }
}

export class StatusWidgetsController {
  readonly #feed = stateFeed('system-status');
  widgets = $state.raw<TopBarWidgetsPreference>(getInitialShellPreferences().topBarWidgets);
  /** The preference has been read from Rust (or Rust is unreachable and the first-paint cache stands). */
  ready = $state(false);

  /**
   * True while any chip is switched on: the subscription follows this. It waits for the confirmed preference so
   * a window whose saved choice is "all off" never subscribes on the way up from the defaults.
   */
  readonly anyEnabled = $derived(this.ready && STATUS_CHIP_KEYS.some((key) => this.widgets[key]));

  /**
   * The snapshot to render, or null. A malformed payload, an outstanding error frame or a feed that gave up all
   * hide the widgets; the next valid snapshot clears the error and brings them back.
   */
  readonly status: SystemStatus | null = $derived.by(() => {
    if (this.#feed.error !== null || this.#feed.status === 'error') return null;
    return parseSystemStatus(this.#feed.value);
  });

  /** Follow the `topBarWidgets` preference (confirmed value, then every accepted change). Returns the stop function. */
  followPreferences(): () => void {
    return followConfirmedPreferences((preferences) => {
      this.widgets = preferences.topBarWidgets;
      this.ready = true;
    }, 'Top bar status widgets');
  }

  /** Subscribe to the feed (reference counted). Returns the idempotent release. */
  retain(): () => void {
    return this.#feed.start();
  }
}
