/**
 * Renderer side of the Rust state feed (`src-tauri/src/state_feed`): one reactive store per topic.
 *
 * `start()` subscribes (reference counted) and Rust answers with the current snapshot over a `Channel`,
 * so a surface needs no pull command, no event and no timer. A frame is applied only when it belongs to
 * the live owner token and its `(epoch, version)` key is newer than the last accepted one; every applied
 * frame is acknowledged so Rust's bounded in-flight window frees. The last value is kept (and reported
 * `stale`) while the feed is not live, so a remounted surface paints at once and refreshes on the first
 * new snapshot.
 *
 * Mutation commands never feed this store: state follows the feed only.
 */
import { IPC_COMMANDS } from '../ipc/commands.js';
import { Channel } from '../ipc/channel.js';
import { invoke } from '../ipc/invoke.js';
import type { StateTopic, StateTopicPayloads } from './stateFeedTopics';

export type StateFeedStatus = 'idle' | 'connecting' | 'live' | 'closed' | 'error';
export type StateFeedErrorCode =
  | 'unauthorized' | 'unavailable' | 'too_large' | 'failed' | 'subscribe_failed' | 'superseded' | 'stalled' | 'revoked';
export type StateFeedError = { code: StateFeedErrorCode };
export type StateFeedKey = { epoch: number; version: number };

export interface StateFeedDeps {
  invoke: (command: string, args: Record<string, unknown>) => Promise<unknown>;
  createChannel: () => { onmessage: (message: unknown) => void };
  setTimeout: (handler: () => void, ms: number) => unknown;
  clearTimeout: (handle: unknown) => void;
  retryDelaysMs: readonly number[];
}

/** Resubscribe delays after a stall, a revocation or a transient subscribe failure; then the feed errors. */
const RETRY_DELAYS_MS = [50, 200, 1_000, 5_000] as const;

const defaultDeps: StateFeedDeps = {
  invoke: (command, args) => invoke(command, args),
  createChannel: () => new Channel<unknown>() as unknown as { onmessage: (message: unknown) => void },
  // Looked up per call, so a test's fake timers (installed after this module loaded) apply.
  setTimeout: (handler, ms) => globalThis.setTimeout(handler, ms),
  clearTimeout: (handle) => globalThis.clearTimeout(handle as ReturnType<typeof setTimeout>),
  retryDelaysMs: RETRY_DELAYS_MS
};

/**
 * Owner tokens are strictly increasing within one window document, across every feed, and across document
 * reloads of the same window: Rust keeps the live owner of a subscription and refuses a lower one as stale,
 * so a counter that restarted at 1 after a reload would be refused until the old subscription is dropped.
 * The seed is the document's start time in microseconds (about 1.8e15, below 2^53); one document would
 * need over a thousand subscribes per millisecond of reload time to reach the next document's seed.
 */
let ownerCounter = Math.floor((globalThis.performance?.timeOrigin ?? Date.now()) * 1000);
const instances = new Map<StateTopic, StateFeed<unknown>>();

const isNewer = (key: StateFeedKey, last: StateFeedKey | null) =>
  !last || key.epoch > last.epoch || (key.epoch === last.epoch && key.version > last.version);

interface WireFrame {
  kind?: unknown;
  topic?: unknown;
  owner?: unknown;
  epoch?: unknown;
  version?: unknown;
  payload?: unknown;
  code?: unknown;
  reason?: unknown;
}

export class StateFeed<T> {
  readonly topic: StateTopic;
  readonly #deps: StateFeedDeps;
  #refs = 0;
  #owner = 0;
  #channel: { onmessage: (message: unknown) => void } | null = null;
  #last: StateFeedKey | null = null;
  #attempt = 0;
  #timer: unknown = null;
  /** Owners whose `subscribe_state` call has not settled: their landing decides about unsubscribing. */
  readonly #landing = new Set<number>();
  #value = $state.raw<T | undefined>(undefined);
  #status = $state<StateFeedStatus>('idle');
  #error = $state.raw<StateFeedError | null>(null);
  #key = $state.raw<StateFeedKey | null>(null);
  #refreshing: Promise<T> | null = null;
  #queuedRefresh: Promise<T> | null = null;
  readonly #listeners = new Set<(value: T) => void>();
  #waiters: Array<{ resolve: (value: T) => void; reject: (error: Error) => void }> = [];

  constructor(topic: StateTopic, deps: StateFeedDeps) {
    this.topic = topic;
    this.#deps = deps;
  }

  /** The last accepted snapshot; kept while the feed is stale. */
  get value(): T | undefined {
    return this.#value;
  }

  /** True whenever a value exists and the feed is not live, or an error frame is outstanding. */
  get stale(): boolean {
    return this.#value !== undefined && (this.#status !== 'live' || this.#error !== null);
  }

  get status(): StateFeedStatus {
    return this.#status;
  }

  get error(): StateFeedError | null {
    return this.#error;
  }

  get key(): StateFeedKey | null {
    return this.#key;
  }

  /** Reference counted: the first start subscribes, the last release unsubscribes. The release is idempotent. */
  start(): () => void {
    this.#refs += 1;
    if (this.#refs === 1) {
      this.#attempt = 0;
      this.#subscribe();
    }
    let released = false;
    return () => {
      if (released) return;
      released = true;
      this.#refs -= 1;
      if (this.#refs === 0) this.#disconnect();
    };
  }

  /** Resolves with the next accepted snapshot; rejects if the feed is released, ends for good or reports an error first. */
  next(): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      this.#waiters.push({ resolve, reject });
    });
  }

  /**
   * Forgets the held value and key, for a payload that must not outlive the surface that showed it (speech
   * transcripts). Does nothing while the feed is started.
   */
  discard(): void {
    if (this.#refs > 0) return;
    this.#value = undefined;
    this.#key = null;
    this.#last = null;
    this.#error = null;
  }

  /**
   * Resolves with a snapshot Rust read after this call: the feed subscribes afresh (a higher owner), and the
   * first frame of a subscription is the current state. For the one caller that must merge onto the newest
   * committed state before it writes (a save onto fresh settings); a held value cannot promise that, because a
   * newer frame may still be in flight. Rejects if the feed is not started, ends for good or reports an error.
   */
  refresh(): Promise<T> {
    if (this.#refs === 0) return Promise.reject(new Error(`state feed ${this.topic} is not started`));
    if (this.#refreshing === null) return this.#startRefresh();
    // A resubscribe is already outstanding and its frame may have been read before this caller's commit, so it
    // cannot answer this call. Callers that arrive meanwhile share ONE follow-up resubscribe, sent after it settles.
    this.#queuedRefresh ??= this.#refreshing
      .catch(() => undefined)
      .then(() => {
        this.#queuedRefresh = null;
        return this.refresh();
      });
    return this.#queuedRefresh;
  }

  #startRefresh(): Promise<T> {
    const next = this.next();
    // The new subscribe supersedes the old owner in Rust, so there is no unsubscribe (no demand edge, no worker restart).
    this.#dropConnection(false);
    this.#attempt = 0;
    this.#subscribe();
    const settled = next.finally(() => {
      if (this.#refreshing === settled) this.#refreshing = null;
    });
    this.#refreshing = settled;
    return settled;
  }

  /** Called once per applied snapshot, after state and key are updated. A throwing listener never stalls the feed. */
  onSnapshot(listener: (value: T) => void): () => void {
    this.#listeners.add(listener);
    return () => {
      this.#listeners.delete(listener);
    };
  }

  #subscribe(): void {
    this.#status = 'connecting';
    const owner = ++ownerCounter;
    this.#owner = owner;
    this.#last = null;
    const channel = this.#deps.createChannel();
    channel.onmessage = (message) => this.#onFrame(owner, message);
    this.#channel = channel;
    this.#landing.add(owner);
    this.#call(IPC_COMMANDS.subscribeState, { topic: this.topic, owner, channel }).then(
      () => {
        this.#landing.delete(owner);
        // Released (or superseded by a newer subscribe) while the call was in flight: undo it now.
        if (this.#refs === 0 || this.#owner !== owner) void this.#unsubscribe(owner);
      },
      (error: unknown) => {
        this.#landing.delete(owner);
        if (this.#refs === 0 || this.#owner !== owner) return;
        const code = (error as { code?: unknown } | null)?.code;
        if (code === 'unauthorized') {
          this.#fail('unauthorized');
        } else if (code === 'unavailable') {
          this.#close();
        } else {
          this.#retry('subscribe_failed');
        }
      }
    );
  }

  #fail(code: StateFeedErrorCode): void {
    this.#status = 'error';
    this.#error = { code };
    this.#rejectWaiters(`state feed ${this.topic} failed (${code})`);
  }

  /** The feed ended for good (no retry): a caller waiting for the next snapshot must not wait forever. */
  #close(): void {
    this.#status = 'closed';
    this.#rejectWaiters(`state feed ${this.topic} is closed`);
  }

  #rejectWaiters(message: string): void {
    for (const waiter of this.#waiters.splice(0)) waiter.reject(new Error(message));
  }

  /** Resubscribes with a new owner after the next backoff step; past the last step the feed errors. */
  #retry(code: StateFeedErrorCode): void {
    const delay = this.#deps.retryDelaysMs[this.#attempt];
    if (delay === undefined) {
      this.#fail(code);
      return;
    }
    this.#attempt += 1;
    this.#status = 'connecting';
    this.#timer = this.#deps.setTimeout(() => {
      this.#timer = null;
      if (this.#refs > 0) this.#subscribe();
    }, delay);
  }

  #unsubscribe(owner: number): Promise<unknown> {
    // Best effort: a subscription that is already gone is not an error worth surfacing.
    return this.#call(IPC_COMMANDS.unsubscribeState, { topic: this.topic, owner }).catch(() => undefined);
  }

  /** One IPC call as a promise: a transport that throws synchronously rejects instead. */
  #call(command: string, args: Record<string, unknown>): Promise<unknown> {
    try {
      return Promise.resolve(this.#deps.invoke(command, args));
    } catch (error) {
      return Promise.reject(error);
    }
  }

  /** Ends the live subscription (timer, channel, owner) without touching the waiters or the reference count. */
  #dropConnection(unsubscribe: boolean): void {
    if (this.#timer !== null) {
      this.#deps.clearTimeout(this.#timer);
      this.#timer = null;
    }
    const owner = this.#owner;
    // Late frames of the released subscription are ignored, and nothing holds the channel any more.
    if (this.#channel) this.#channel.onmessage = () => undefined;
    this.#channel = null;
    this.#status = 'idle';
    // A call still in flight unsubscribes itself when it lands.
    if (unsubscribe && owner !== 0 && !this.#landing.has(owner)) void this.#unsubscribe(owner);
  }

  #disconnect(): void {
    this.#dropConnection(true);
    this.#rejectWaiters(`state feed ${this.topic} was released`);
  }

  #onFrame(owner: number, raw: unknown): void {
    const frame = raw as WireFrame | null;
    if (!frame || typeof frame !== 'object' || owner !== this.#owner || this.#refs === 0) return;
    if (frame.owner !== owner || frame.topic !== this.topic) return;
    if (frame.kind === 'snapshot' || frame.kind === 'error') {
      const key = { epoch: Number(frame.epoch), version: Number(frame.version) };
      if (!Number.isSafeInteger(key.epoch) || !Number.isSafeInteger(key.version) || !isNewer(key, this.#last)) return;
      this.#last = key;
      this.#key = key;
      if (frame.kind === 'snapshot') this.#apply(frame.payload as T);
      else {
        this.#error = { code: String(frame.code) as StateFeedErrorCode };
        // A caller waiting for the next snapshot must not hang on a source that cannot produce one.
        this.#rejectWaiters(`state feed ${this.topic} reported ${this.#error.code}`);
      }
      // Acknowledge after state is updated, so the server's window frees only for frames that were applied.
      void this.#call(IPC_COMMANDS.ackState, { topic: this.topic, owner, epoch: key.epoch, version: key.version })
        .catch(() => undefined);
      return;
    }
    if (frame.kind === 'closed') this.#onClosed(String(frame.reason));
  }

  #apply(value: T): void {
    this.#value = value;
    this.#error = null;
    this.#status = 'live';
    this.#attempt = 0;
    for (const listener of [...this.#listeners]) {
      try {
        listener(value);
      } catch (error) {
        console.error(`[jasonshell] state feed listener failed (${this.topic})`, error);
      }
    }
    for (const waiter of this.#waiters.splice(0)) waiter.resolve(value);
  }

  #onClosed(reason: string): void {
    if (reason === 'shutdown') {
      this.#close();
    } else if (reason === 'superseded') {
      this.#fail('superseded');
    } else if (reason === 'stalled' || reason === 'revoked') {
      this.#retry(reason);
    }
  }
}

/** The window's feed of `topic` (a singleton per topic), or a private one when `deps` are given. */
export function stateFeed<K extends StateTopic>(topic: K, deps?: Partial<StateFeedDeps>): StateFeed<StateTopicPayloads[K]> {
  if (deps) return new StateFeed<StateTopicPayloads[K]>(topic, { ...defaultDeps, ...deps });
  let feed = instances.get(topic);
  if (!feed) {
    feed = new StateFeed<unknown>(topic, defaultDeps);
    instances.set(topic, feed);
  }
  return feed as StateFeed<StateTopicPayloads[K]>;
}

/** Test seam: forget every singleton so each test starts from an idle store. */
export function resetStateFeedsForTests(): void {
  instances.clear();
}
