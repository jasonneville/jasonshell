// In-memory stand-in for the Rust state feed (src-tauri/src/state_feed, contract in item7-contract.md) for component
// tests (vitest, stub `Channel`) and browser fixtures (real `Channel` through `installPageMockIpc`).
//
// It models the server rules a renderer store relies on, so store/surface tests exercise realistic ordering:
//  * `subscribe_state(topic, owner, channel)` authorises the caller window, replaces an older owner (old channel gets
//    `closed{superseded}`), and queues an immediate snapshot;
//  * delivery is latest-wins with a bounded in-flight window (default 2) and cumulative `ack_state`;
//  * `publish` bumps the version, `resetEpoch` bumps the epoch, `fail`/`close` push error/closed frames;
//  * `pushRaw` injects an arbitrary frame (duplicate, stale, out-of-order, foreign owner) to attack the store.
// Nothing here is production code; the real rules are pinned by src-tauri/tests/state_feed_hub.rs.

export type FeedTopic = string;
export type FeedFrame =
  | { kind: 'snapshot'; topic: string; owner: number; epoch: number; version: number; payload: unknown }
  | { kind: 'error'; topic: string; owner: number; epoch: number; version: number; code: 'unavailable' | 'too_large' | 'failed' }
  | { kind: 'closed'; topic: string; owner: number; epoch: number; version: number; reason: 'superseded' | 'stalled' | 'revoked' | 'shutdown' };

export const FEED_COMMANDS = ['subscribe_state', 'ack_state', 'unsubscribe_state'] as const;
export const NOT_A_FEED_COMMAND = Symbol('not-a-feed-command');

type ChannelLike = string | { onmessage: (message: unknown) => void };
type Key = readonly [number, number];
const keyOf = (epoch: number, version: number): Key => [epoch, version];
const after = (a: Key, b: Key | null) => !b || a[0] > b[0] || (a[0] === b[0] && a[1] > b[1]);
const atOrBefore = (a: Key, b: Key) => !after(a, b);

interface Sub {
  label: string;
  topic: string;
  owner: number;
  send: (frame: FeedFrame) => void;
  sent: Key | null;
  acked: Key | null;
  outstanding: Key[];
}

export interface FakeStateFeedOptions {
  /** Unacknowledged frames allowed per subscriber (server default 2). */
  inFlight?: number;
  /** Per-topic authorised windows; topics not listed accept every window. */
  windows?: Record<string, readonly string[]>;
}

export interface SubscribeCall { label: string; topic: string; owner: number }
export interface AckCall { label: string; topic: string; owner: number; epoch: number; version: number }

/** Wire a Channel argument to a function that delivers one frame (stub `Channel` object or `__CHANNEL__:<id>` string). */
function senderFor(channel: ChannelLike): (frame: FeedFrame) => void {
  if (typeof channel !== 'string') return (frame) => channel.onmessage(frame);
  const id = Number(channel.replace('__CHANNEL__:', ''));
  let index = 0;
  return (frame) => {
    const internals = (globalThis as unknown as { window?: { __TAURI_INTERNALS__?: { runCallback?: (id: number, data: unknown) => void } } }).window?.__TAURI_INTERNALS__;
    internals?.runCallback?.(id, { message: frame, index: index++ });
  };
}

export function createFakeStateFeed(initial: Record<string, unknown> = {}, options: FakeStateFeedOptions = {}) {
  const inFlight = options.inFlight ?? 2;
  const topics = new Map<string, { epoch: number; version: number; payload: unknown }>();
  const subs = new Map<string, Sub>();
  const subscribeCalls: SubscribeCall[] = [];
  const ackCalls: AckCall[] = [];
  const unsubscribeCalls: { label: string; topic: string; owner: number; removed: boolean }[] = [];
  const snapshotSources = new Map<string, (label: string) => unknown>();
  let failure = new Map<string, 'unavailable' | 'too_large' | 'failed'>();
  /** Topics whose delivery is paused (a slow first snapshot): the subscribe call settles, no frame follows. */
  const held = new Set<string>();
  for (const [topic, payload] of Object.entries(initial)) topics.set(topic, { epoch: 1, version: 0, payload });

  const slot = (label: string, topic: string) => `${label}\u0000${topic}`;
  const topicState = (topic: string) => {
    let state = topics.get(topic);
    if (!state) { state = { epoch: 1, version: 0, payload: undefined }; topics.set(topic, state); }
    return state;
  };

  function pump(topic?: string) {
    for (const sub of [...subs.values()]) {
      if (topic && sub.topic !== topic) continue;
      if (held.has(sub.topic)) continue;
      const state = topicState(sub.topic);
      const key = keyOf(state.epoch, state.version);
      if (sub.outstanding.length >= inFlight || (sub.sent && !after(key, sub.sent))) continue;
      sub.sent = key;
      sub.outstanding.push(key);
      const code = failure.get(sub.topic);
      const frame: FeedFrame = code
        ? { kind: 'error', topic: sub.topic, owner: sub.owner, epoch: key[0], version: key[1], code }
        : { kind: 'snapshot', topic: sub.topic, owner: sub.owner, epoch: key[0], version: key[1],
            payload: snapshotSources.get(sub.topic)?.(sub.label) ?? state.payload };
      sub.send(frame);
    }
  }

  function invoke(command: string, args: Record<string, unknown>, label = 'top-bar'): unknown {
    const topic = String(args.topic);
    const owner = Number(args.owner);
    if (command === 'subscribe_state') {
      subscribeCalls.push({ label, topic, owner });
      const allowed = options.windows?.[topic];
      if (allowed && !allowed.includes(label)) throw Object.assign(new Error('Unauthorized caller for command subscribe_state'), { code: 'unauthorized' });
      if (!Number.isSafeInteger(owner) || owner <= 0) throw Object.assign(new Error('invalid owner'), { code: 'invalid' });
      const existing = subs.get(slot(label, topic));
      if (existing) {
        if (existing.owner === owner) throw Object.assign(new Error('duplicate subscription'), { code: 'invalid' });
        if (existing.owner > owner) throw Object.assign(new Error('stale'), { code: 'stale' });
        const state = topicState(topic);
        existing.send({ kind: 'closed', topic, owner: existing.owner, epoch: state.epoch, version: state.version, reason: 'superseded' });
      }
      const state = topicState(topic);
      subs.set(slot(label, topic), { label, topic, owner, send: senderFor(args.channel as ChannelLike), sent: null, acked: null, outstanding: [] });
      queueMicrotask(() => pump(topic)); // the first frame follows the command, never precedes the registration
      return { epoch: state.epoch, version: state.version };
    }
    if (command === 'ack_state') {
      const call = { label, topic, owner, epoch: Number(args.epoch), version: Number(args.version) };
      ackCalls.push(call);
      const sub = subs.get(slot(label, topic));
      const key = keyOf(call.epoch, call.version);
      if (sub && sub.owner === owner && sub.sent && atOrBefore(key, sub.sent) && after(key, sub.acked)) {
        sub.acked = key;
        sub.outstanding = sub.outstanding.filter((k) => after(k, key));
        pump(topic);
      }
      return undefined;
    }
    if (command === 'unsubscribe_state') {
      const sub = subs.get(slot(label, topic));
      const removed = !!sub && sub.owner === owner;
      if (removed) subs.delete(slot(label, topic));
      unsubscribeCalls.push({ label, topic, owner, removed });
      return undefined;
    }
    return NOT_A_FEED_COMMAND;
  }

  const api = {
    /** True for the three feed commands. */
    handles: (command: string) => (FEED_COMMANDS as readonly string[]).includes(command),
    /** Handle a feed command as window `label`; other commands return NOT_A_FEED_COMMAND. */
    invoke,
    /** Wrap another invoke implementation: feed commands go to this server, everything else to `next`. */
    wrap(next: (command: string, args?: Record<string, unknown>) => unknown, label = 'top-bar') {
      return async (command: string, args: Record<string, unknown> = {}) => (api.handles(command) ? invoke(command, args, label) : next(command, args));
    },
    /** Server-side change: bump version, store payload (or derive per label), push latest-wins. */
    publish(topic: string, payload: unknown) { const state = topicState(topic); state.version += 1; state.payload = payload; pump(topic); },
    /** Derive the payload per window label at send time (per-window projection, e.g. redaction). */
    project(topic: string, source: (label: string) => unknown) { snapshotSources.set(topic, source); },
    resetEpoch(topic: string, payload?: unknown) { const state = topicState(topic); state.epoch += 1; state.version = 0; if (payload !== undefined) state.payload = payload; pump(topic); },
    fail(topic: string, code: 'unavailable' | 'too_large' | 'failed' | null) { if (code) failure.set(topic, code); else failure.delete(topic); if (!code) return; const state = topicState(topic); state.version += 1; pump(topic); },
    clearFailures() { failure = new Map(); },
    /** Pause frame delivery of `topic` (Rust still producing its snapshot); `release` delivers the latest state. */
    hold(topic: string) { held.add(topic); },
    release(topic: string) { held.delete(topic); pump(topic); },
    /** Server closes every subscription of `topic` with a Closed frame and forgets them. */
    close(topic: string, reason: 'stalled' | 'revoked' | 'shutdown', label?: string) {
      for (const sub of [...subs.values()]) {
        if (sub.topic !== topic || (label && sub.label !== label)) continue;
        const state = topicState(topic);
        sub.send({ kind: 'closed', topic, owner: sub.owner, epoch: state.epoch, version: state.version, reason });
        subs.delete(slot(sub.label, sub.topic));
      }
    },
    /** Window destroyed: drop its subscriptions silently (what Rust does on WindowEvent::Destroyed). */
    dropWindow(label: string) { for (const sub of [...subs.values()]) if (sub.label === label) subs.delete(slot(sub.label, sub.topic)); },
    /** Send any frame to the current subscriber of (label, topic) without touching server state. */
    pushRaw(topic: string, frame: Partial<FeedFrame> & { kind: FeedFrame['kind'] }, label = 'top-bar') {
      const sub = subs.get(slot(label, topic));
      if (!sub) throw new Error(`no subscriber for ${label}/${topic}`);
      sub.send({ topic, owner: sub.owner, epoch: 1, version: 0, ...frame } as FeedFrame);
    },
    owner: (topic: string, label = 'top-bar') => subs.get(slot(label, topic))?.owner ?? null,
    subscribers: (topic: string) => [...subs.values()].filter((sub) => sub.topic === topic).map((sub) => ({ label: sub.label, owner: sub.owner })),
    position: (topic: string) => { const state = topicState(topic); return { epoch: state.epoch, version: state.version }; },
    subscribeCalls, ackCalls, unsubscribeCalls,
    reset() { subs.clear(); topics.clear(); subscribeCalls.length = 0; ackCalls.length = 0; unsubscribeCalls.length = 0; snapshotSources.clear(); failure = new Map(); held.clear(); },
  };
  return api;
}

export type FakeStateFeed = ReturnType<typeof createFakeStateFeed>;
