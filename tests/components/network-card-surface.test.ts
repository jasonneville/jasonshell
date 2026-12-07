import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import userEvent from '@testing-library/user-event';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { tauriMocks } from './setup';
import openPayload from '../fixtures/network-card-open-payload.json';
import NetworkCardSurface from '../../src/components/NetworkCardSurface.svelte';

// Network card (window `network-card`, src/components/NetworkCardSurface.svelte): a VIEW (hoverable, never focusable). The top bar owns the data and pushes
// the finished model in `network-card:open { card }` (a re-send while visible is an update); `network-card:closed` clears it.
// The window is non-activating and the pointer MAY enter it (it hides only after the pointer leaves the card), so the panel reports
// hover to the top bar and sizes its window to the visible card. The whole tree is `aria-hidden="true"` (the bar describes the
// readout itself) and nothing in it is focusable or clickable.
//  * pointerenter / pointerleave on `network-card-panel` -> `relay_shell_event { event: { event: 'network-card:hover', payload: { state: 'enter' | 'leave' } } }`;
//  * while a card is shown a ResizeObserver on the panel -> `fit_network_card { request: { heightLogical } }` with the panel's border-box
//    height rounded UP, once per distinct height (first measure included); nothing while closed; the observer is disconnected on close and unmount;
//  * no `pointer-events: none` on the root or the panel; pointerdown and mousedown on the root call preventDefault (a click inside the
//    card must not start a text selection or steal focus); `user-select: none` on the panel (asserted in the browser spec, jsdom has no CSS).
//
// Seams pinned for the implementer:
//  * root `data-testid="network-card"` with `aria-hidden="true"`, rendered from mount (so a theme paints the transparent shell);
//    it carries `data-kind` = the card kind once a card is shown and no `data-kind` before/after;
//  * opaque 300px panel `data-testid="network-card-panel"`, only while a card is shown;
//  * header: `network-card-kind` (the glyph disc; its svg lights `signalBars` Wi-Fi parts: lit = paths without `.is-unlit`),
//    `network-card-title`, `network-card-sub`, optional `network-card-chip` with `data-tone` (ok|warn|neutral) and
//    `data-shield="true"` when it shows the shield glyph;
//  * rows: `<dl>` with one `dt` label and one `dd` value per row (duplicate labels must not crash), all text, never markup;
//  * no invoke except the readiness handshake (the App shell owns it), `fit_network_card` and the hover relay; no feed subscription, no focusable element.
type Card = {
  kind: string; signalBars: number | null; title: string; subtitle: string;
  chip: { tone: string; text: string; shield: boolean } | null; rows: Array<{ label: string; value: string }>;
};
const WIFI: Card = {
  kind: 'wifi', signalBars: 4, title: 'Home-5G', subtitle: 'Connected · 26 m',
  chip: { tone: 'neutral', text: 'WPA3', shield: true },
  rows: [
    { label: 'Band / ch', value: '5 GHz · 44' }, { label: 'Standard', value: 'Wi-Fi 6' }, { label: 'Link speed', value: '866 Mbps' },
    { label: 'IPv4', value: '192.168.1.23/24' }, { label: 'DNS', value: '1.1.1.1, 8.8.8.8' }, { label: 'Adapter', value: 'Intel(R) Wi-Fi 6 AX201 160MHz' }
  ]
};
const OFFLINE: Card = {
  kind: 'offline', signalBars: null, title: 'Offline', subtitle: 'No connection', chip: null,
  rows: [{ label: 'Last network', value: 'Home-5G' }, { label: 'Disconnected', value: '26 m ago' }, { label: 'Wi-Fi', value: 'Not connected' }, { label: 'Ethernet', value: 'No adapter' }]
};
const card = (over: Partial<Card> = {}): Card => ({ ...WIFI, ...over });

let ipc = createMockIpc();
let events = createMockEvents();

// jsdom has no layout and no ResizeObserver: a controllable stand-in plus a mutable panel height.
let panelHeight = 143.2;
type Observer = { callback: ResizeObserverCallback; targets: Set<Element>; disconnected: boolean };
let observers: Observer[] = [];
let restoreRect: () => void = () => {};
class FakeResizeObserver {
  readonly #entry: Observer;
  constructor(callback: ResizeObserverCallback) {
    this.#entry = { callback, targets: new Set(), disconnected: false };
    observers.push(this.#entry);
  }
  observe(target: Element) { this.#entry.targets.add(target); }
  unobserve(target: Element) { this.#entry.targets.delete(target); }
  disconnect() { this.#entry.targets.clear(); this.#entry.disconnected = true; }
}
const liveObservers = () => observers.filter((observer) => !observer.disconnected && observer.targets.size > 0);
/** Fire every live observer as the browser would after a layout change of the panel to `height`. */
function resizeTo(height: number) {
  panelHeight = height;
  for (const observer of liveObservers()) {
    const entries = [...observer.targets].map((target) => ({
      target, contentRect: { width: 300, height, top: 0, left: 0, right: 300, bottom: height, x: 0, y: 0 },
      borderBoxSize: [{ inlineSize: 300, blockSize: height }], contentBoxSize: [{ inlineSize: 300, blockSize: height }], devicePixelContentBoxSize: []
    }));
    observer.callback(entries as unknown as ResizeObserverEntry[], {} as ResizeObserver);
  }
}

beforeEach(() => {
  panelHeight = 143.2;
  observers = [];
  vi.stubGlobal('ResizeObserver', FakeResizeObserver);
  const original = Element.prototype.getBoundingClientRect;
  Element.prototype.getBoundingClientRect = function (this: Element) {
    if (this.getAttribute('data-testid') === 'network-card-panel') {
      return { x: 0, y: 0, left: 0, top: 0, right: 300, bottom: panelHeight, width: 300, height: panelHeight, toJSON: () => ({}) } as DOMRect;
    }
    return original.call(this);
  };
  restoreRect = () => { Element.prototype.getBoundingClientRect = original; };
  ipc = createMockIpc({}, { strict: false });
  events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(ipc.invoke as never);
  tauri.listen.mockImplementation(events.listen);
});
afterEach(() => { restoreRect(); vi.unstubAllGlobals(); vi.restoreAllMocks(); });

const root = () => screen.getByTestId('network-card');
const panel = () => screen.queryByTestId('network-card-panel');
const text = (id: string) => screen.queryByTestId(id)?.textContent?.trim() ?? null;
const rows = () => Array.from(root().querySelectorAll('dt')).map((dt) => [dt.textContent!.trim(), dt.nextElementSibling?.textContent?.trim()]);
const litParts = () => {
  const svg = screen.getByTestId('network-card-kind').querySelector('svg')!;
  return svg.querySelectorAll('path').length - svg.querySelectorAll('.is-unlit').length;
};
async function show(payload: unknown) {
  await waitFor(() => expect(events.listenerCount('network-card:open')).toBe(1));
  await events.emit('network-card:open', payload);
}

describe('mount', () => {
  it('renders an aria-hidden root, no card, and listens for open and closed', async () => {
    render(NetworkCardSurface);
    expect(root().getAttribute('aria-hidden')).toBe('true');
    expect(panel()).toBeNull();
    expect(root().hasAttribute('data-kind')).toBe(false);
    await waitFor(() => expect(events.listenerCount('network-card:open')).toBe(1));
    expect(events.listenerCount('network-card:closed')).toBe(1);
  });

  it('calls no command except the readiness handshake, fit_network_card and the hover relay, and has no focusable or interactive element', async () => {
    const view = render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    await events.emit('network-card:closed');
    expect(ipc.calls.map((call) => call.command).filter((command) => !['surface_ready', 'fit_network_card', 'relay_shell_event'].includes(command))).toEqual([]);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    expect(view.container.querySelectorAll('button, a, input, select, textarea, [tabindex], [contenteditable]')).toHaveLength(0);
    expect(root().querySelectorAll('[role="button"], [role="link"]')).toHaveLength(0);
  });

  it('unmount releases its listeners', async () => {
    const view = render(NetworkCardSurface);
    await waitFor(() => expect(events.listenerCount('network-card:open')).toBe(1));
    view.unmount();
    await waitFor(() => expect(events.listenerCount('network-card:open')).toBe(0));
    expect(events.listenerCount('network-card:closed')).toBe(0);
  });
});

describe('shared wire fixture', () => {
  it('renders the Rust-shaped open payload fed verbatim (the wrapped { card } object, not a bare card)', async () => {
    render(NetworkCardSurface);
    await show(openPayload);
    await screen.findByText('Home-5G');
    expect(root().getAttribute('data-kind')).toBe('wifi');
    expect(text('network-card-sub')).toBe('Connected · 26 m');
    expect(text('network-card-chip')).toContain('WPA3');
    expect(rows()).toEqual(openPayload.card.rows.map((row) => [row.label, row.value]));
    expect(litParts()).toBe(openPayload.card.signalBars);
  });

  it('a bare card (the shape that once shipped by mistake) paints nothing', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    render(NetworkCardSurface);
    await show(openPayload.card);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(panel()).toBeNull();
  });
});

describe('connected Wi-Fi', () => {
  it('shows the SSID title, subtitle, security chip with the shield, and the spec rows in order', async () => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    expect(root().getAttribute('data-kind')).toBe('wifi');
    expect(panel()).toBeTruthy();
    expect(text('network-card-title')).toBe('Home-5G');
    expect(text('network-card-sub')).toBe('Connected · 26 m');
    expect(text('network-card-chip')).toContain('WPA3');
    expect(screen.getByTestId('network-card-chip').getAttribute('data-tone')).toBe('neutral');
    expect(screen.getByTestId('network-card-chip').getAttribute('data-shield')).toBe('true');
    expect(rows()).toEqual(WIFI.rows.map((row) => [row.label, row.value]));
  });

  it.each([[1], [2], [3], [4]])('lights %i Wi-Fi parts for signalBars %i', async (bars) => {
    render(NetworkCardSurface);
    await show({ card: card({ signalBars: bars }) });
    await screen.findByText('Home-5G');
    expect(litParts()).toBe(bars);
  });

  it.each([['ok', 'Online', false], ['warn', 'Metered', false], ['warn', 'No internet', false]])('chip tone %s with text %s', async (tone, label, shield) => {
    render(NetworkCardSurface);
    await show({ card: card({ chip: { tone, text: label, shield } }) });
    await screen.findByText('Home-5G');
    expect(text('network-card-chip')).toBe(label);
    expect(screen.getByTestId('network-card-chip').getAttribute('data-tone')).toBe(tone);
    expect(screen.getByTestId('network-card-chip').hasAttribute('data-shield')).toBe(false);
  });

  it('a null chip renders no chip element', async () => {
    render(NetworkCardSurface);
    await show({ card: card({ chip: null }) });
    await screen.findByText('Home-5G');
    expect(screen.queryByTestId('network-card-chip')).toBeNull();
  });
});

describe('other kinds', () => {
  it.each([
    ['ethernet', { kind: 'ethernet', signalBars: null, title: 'Ethernet 2', subtitle: 'Connected', chip: { tone: 'ok', text: 'Online', shield: false }, rows: [{ label: 'Link speed', value: '1 Gbps' }, { label: 'Adapter', value: 'Realtek PCIe GbE' }] }],
    ['cellular', { kind: 'cellular', signalBars: null, title: 'Cellular', subtitle: 'Connected', chip: { tone: 'ok', text: 'Online', shield: false }, rows: [{ label: 'Link speed', value: '150 Mbps' }] }],
    ['other', { kind: 'other', signalBars: null, title: 'Ethernet 3', subtitle: 'Connected, limited internet', chip: null, rows: [{ label: 'Adapter', value: 'RNDIS Gadget' }] }],
    ['unknown', { kind: 'unknown', signalBars: null, title: 'Network', subtitle: 'Status unknown', chip: null, rows: [] }]
  ] as Array<[string, Card]>)('renders a %s card', async (kind, model) => {
    render(NetworkCardSurface);
    await show({ card: model });
    await screen.findByText(model.title);
    expect(root().getAttribute('data-kind')).toBe(kind);
    expect(text('network-card-sub')).toBe(model.subtitle);
    expect(rows()).toEqual(model.rows.map((row) => [row.label, row.value]));
    expect(screen.getByTestId('network-card-kind')).toBeTruthy();
  });

  it('an offline card has the Offline header, no chip, and the transport rows', async () => {
    render(NetworkCardSurface);
    await show({ card: OFFLINE });
    await screen.findByText('Offline');
    expect(root().getAttribute('data-kind')).toBe('offline');
    expect(text('network-card-sub')).toBe('No connection');
    expect(screen.queryByTestId('network-card-chip')).toBeNull();
    expect(rows()).toEqual([['Last network', 'Home-5G'], ['Disconnected', '26 m ago'], ['Wi-Fi', 'Not connected'], ['Ethernet', 'No adapter']]);
  });

  it('a header-only card has no rows element content', async () => {
    render(NetworkCardSurface);
    await show({ card: card({ rows: [], chip: null }) });
    await screen.findByText('Home-5G');
    expect(root().querySelectorAll('dt, dd')).toHaveLength(0);
  });
});

describe('update path and closing', () => {
  it('a second open event while visible replaces the content in place (same root, same panel)', async () => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    const before = root();
    const panelBefore = panel();
    await events.emit('network-card:open', { card: card({ subtitle: 'Connected · 28 m', rows: [{ label: 'Link speed', value: '433 Mbps' }] }) });
    await waitFor(() => expect(text('network-card-sub')).toBe('Connected · 28 m'));
    expect(rows()).toEqual([['Link speed', '433 Mbps']]);
    expect(root()).toBe(before);
    expect(panel()).toBe(panelBefore);
  });

  it('switching kind updates data-kind and the glyph', async () => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    await events.emit('network-card:open', { card: OFFLINE });
    await waitFor(() => expect(root().getAttribute('data-kind')).toBe('offline'));
    expect(screen.queryByText('Home-5G', { selector: '[data-testid="network-card-title"]' })).toBeNull();
  });

  it('network-card:closed clears the card at once (fade in only: there is no exit animation to wait for)', async () => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    await events.emit('network-card:closed');
    await waitFor(() => expect(panel()).toBeNull(), { timeout: 100 });
    expect(root().hasAttribute('data-kind')).toBe(false);
    expect(root().querySelectorAll('dt, dd')).toHaveLength(0);
    expect(root().getAttribute('aria-hidden')).toBe('true');
  });

  it('can be re-opened after closing', async () => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    await events.emit('network-card:closed');
    await waitFor(() => expect(panel()).toBeNull());
    await events.emit('network-card:open', { card: OFFLINE });
    await screen.findByText('Offline');
  });
});

describe('untrusted text and malformed payloads', () => {
  it('SSID, values and labels are rendered as text, never markup', async () => {
    render(NetworkCardSurface);
    await show({ card: card({ title: '<img src=x onerror=alert(1)>', rows: [{ label: '<b>L</b>', value: '<script>alert(1)</script>' }] }) });
    await screen.findByText('<img src=x onerror=alert(1)>');
    expect(root().querySelector('img, script, b')).toBeNull();
    expect(rows()).toEqual([['<b>L</b>', '<script>alert(1)</script>']]);
  });

  it('duplicate row labels both render and do not crash the keyed list', async () => {
    render(NetworkCardSurface);
    await show({ card: card({ rows: [{ label: 'DNS', value: 'a' }, { label: 'DNS', value: 'b' }] }) });
    await screen.findByText('Home-5G');
    expect(rows()).toEqual([['DNS', 'a'], ['DNS', 'b']]);
  });

  it('renders the largest model Rust accepts (8 rows, 96-char title, 128-char value) without throwing', async () => {
    render(NetworkCardSurface);
    const many = Array.from({ length: 8 }, (_, i) => ({ label: `Row ${i}`, value: 'v'.repeat(128) }));
    await show({ card: card({ title: 'T'.repeat(96), subtitle: 'S'.repeat(96), rows: many }) });
    await waitFor(() => expect(rows()).toHaveLength(8));
    expect(text('network-card-title')).toHaveLength(96);
  });

  it.each([
    ['no payload', undefined],
    ['null', null],
    ['a string', 'card'],
    ['no card', {}],
    ['a non-object card', { card: 3 }],
    ['a card without rows', { card: { kind: 'wifi', title: 't', subtitle: 's', chip: null, signalBars: null } }],
    ['a card with unknown kind', { card: card({ kind: 'satellite' }) }],
    ['rows not an array', { card: { ...WIFI, rows: 'x' } }]
  ])('a malformed open payload (%s) is ignored: nothing is painted from it and the previous card stays', async (_name, payload) => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    render(NetworkCardSurface);
    await show({ card: OFFLINE });
    await screen.findByText('Offline');
    await events.emit('network-card:open', payload);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(text('network-card-title')).toBe('Offline');
    expect(screen.queryByText(/undefined|NaN|\[object/)).toBeNull();
  });

  it('a malformed first payload paints nothing', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    render(NetworkCardSurface);
    await show({ nope: true });
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(panel()).toBeNull();
  });

  it('signalBars outside 1-4 on a Wi-Fi card are clamped to a drawable glyph, never NaN', async () => {
    render(NetworkCardSurface);
    await show({ card: card({ signalBars: 9 }) });
    await screen.findByText('Home-5G');
    expect(litParts()).toBeGreaterThanOrEqual(1);
    expect(within(root()).queryByText(/NaN/)).toBeNull();
  });
});

const fitCalls = () => ipc.argsOf('fit_network_card' as never) as Array<{ request: { heightLogical: number } }>;
// tests/components/setup.ts routes `relay_shell_event` through the relay bridge (tests/support/relayBridge.ts), which stands in for
// Rust's fixed-target delivery: the relayed event arrives as `emitTo(target, event, payload)` and never reaches the ipc mock.
const relayed = () => tauriMocks().emitTo.mock.calls
  .filter(([, event]) => event === 'network-card:hover')
  .map(([target, event, payload]) => ({ target, event, payload })) as Array<{ target: string; event: string; payload: { state: string } }>;

describe('hover relay', () => {
  it('pointer enter and leave on the panel relay network-card:hover enter / leave (delivered to the top bar only)', async () => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    const user = userEvent.setup();
    expect(relayed()).toEqual([]);
    await user.hover(panel()!);
    await waitFor(() => expect(relayed()).toEqual([{ target: 'top-bar', event: 'network-card:hover', payload: { state: 'enter' } }]));
    await user.unhover(panel()!);
    await waitFor(() => expect(relayed()).toEqual([
      { target: 'top-bar', event: 'network-card:hover', payload: { state: 'enter' } },
      { target: 'top-bar', event: 'network-card:hover', payload: { state: 'leave' } }
    ]));
  });

  it('moving between children of the panel does not report a leave', async () => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    const user = userEvent.setup();
    await user.hover(panel()!);
    await user.hover(screen.getByTestId('network-card-title'));
    await user.hover(root().querySelector('dd')!);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(relayed().filter((event) => event.payload.state === 'leave')).toEqual([]);
    expect(relayed().filter((event) => event.payload.state === 'enter').length).toBeGreaterThanOrEqual(1);
  });

  it('a failing relay never throws into the surface', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    tauriMocks().emitTo.mockRejectedValue({ code: 'failed', message: 'no top bar' });
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    const user = userEvent.setup();
    await user.hover(panel()!);
    await user.unhover(panel()!);
    await waitFor(() => expect(relayed().length).toBe(2));
    expect(panel()).toBeTruthy();
  });

  it('the pointer is not blocked by the content: nothing sets pointer-events: none', async () => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    for (const element of [root(), panel()!, ...Array.from(root().querySelectorAll('*'))] as HTMLElement[]) {
      expect(getComputedStyle(element).pointerEvents, element.tagName).not.toBe('none');
    }
  });

  it.each(['pointerDown', 'mouseDown'] as const)('%s on the card root and on its content is default-prevented (no selection start, no focus steal)', async (kind) => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    for (const target of [root(), panel()!, screen.getByTestId('network-card-title'), root().querySelector('dd')!]) {
      const notPrevented = await fireEvent[kind](target as Element, { bubbles: true, cancelable: true });
      expect(notPrevented, `${kind} on ${(target as Element).tagName} must be default-prevented`).toBe(false);
    }
    expect(document.activeElement === document.body || document.activeElement === document.documentElement).toBe(true);
  });

  it('prevention is limited to pointer/mouse down: pointer up, wheel and keyboard events are untouched', async () => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    expect(await fireEvent.pointerUp(panel()!, { bubbles: true, cancelable: true })).toBe(true);
    expect(await fireEvent.wheel(panel()!, { bubbles: true, cancelable: true })).toBe(true);
    expect(await fireEvent.keyDown(panel()!, { key: 'Tab', bubbles: true, cancelable: true })).toBe(true);
  });
});

describe('fitting the window to the visible card', () => {
  it('observes the panel while shown and reports its border-box height rounded up, once per distinct height', async () => {
    render(NetworkCardSurface);
    expect(liveObservers()).toHaveLength(0);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    await waitFor(() => expect(liveObservers().length).toBeGreaterThanOrEqual(1));
    expect([...liveObservers()[0].targets][0]).toBe(panel());
    resizeTo(143.2);
    await waitFor(() => expect(fitCalls()).toEqual([{ request: { heightLogical: 144 } }]));
    resizeTo(143.2);
    resizeTo(143.9);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(fitCalls(), 'same rounded height: no second invoke').toHaveLength(1);
    resizeTo(96.01);
    await waitFor(() => expect(fitCalls().at(-1)).toEqual({ request: { heightLogical: 97 } }));
    expect(fitCalls()).toHaveLength(2);
  });

  it('a content change that changes the height re-fits (an update event with fewer rows)', async () => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    resizeTo(200);
    await waitFor(() => expect(fitCalls().at(-1)).toEqual({ request: { heightLogical: 200 } }));
    await events.emit('network-card:open', { card: OFFLINE });
    await waitFor(() => expect(root().getAttribute('data-kind')).toBe('offline'));
    resizeTo(120);
    await waitFor(() => expect(fitCalls().at(-1)).toEqual({ request: { heightLogical: 120 } }));
  });

  it('never invokes fit while no card is shown and stops observing on close and on unmount', async () => {
    const view = render(NetworkCardSurface);
    resizeTo(100);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(fitCalls()).toHaveLength(0);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    await waitFor(() => expect(liveObservers().length).toBeGreaterThanOrEqual(1));
    await events.emit('network-card:closed');
    await waitFor(() => expect(panel()).toBeNull());
    expect(liveObservers(), 'no observer left on a removed panel').toHaveLength(0);
    const before = fitCalls().length;
    resizeTo(50);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(fitCalls()).toHaveLength(before);
    await events.emit('network-card:open', { card: WIFI });
    await screen.findByText('Home-5G');
    await waitFor(() => expect(liveObservers().length).toBeGreaterThanOrEqual(1));
    view.unmount();
    expect(liveObservers()).toHaveLength(0);
  });

  it('a failing fit is ignored: the card stays painted and later heights still report', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => {});
    ipc.on('fit_network_card' as never, (() => Promise.reject({ code: 'failed', message: 'gone' })) as never);
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    await waitFor(() => expect(liveObservers().length).toBeGreaterThanOrEqual(1));
    resizeTo(150);
    await waitFor(() => expect(fitCalls()).toHaveLength(1));
    resizeTo(180);
    await waitFor(() => expect(fitCalls()).toHaveLength(2));
    expect(panel()).toBeTruthy();
  });

  it('non-finite or zero measurements are never sent to Rust', async () => {
    render(NetworkCardSurface);
    await show({ card: WIFI });
    await screen.findByText('Home-5G');
    await waitFor(() => expect(liveObservers().length).toBeGreaterThanOrEqual(1));
    for (const bad of [0, Number.NaN, Number.POSITIVE_INFINITY, -4]) resizeTo(bad);
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(fitCalls()).toEqual([]);
  });
});
