import { Channel } from '../../ipc/channel.js';
import { IPC_COMMANDS } from '../../ipc/commands.js';
import { EVENTS } from '../../ipc/events.js';
import { invoke } from '../../ipc/invoke.js';
import { listenHere, subscribeAll, type ListenerRegistration } from '../../ipc/subscriptions.js';
import { parseTerminalFrame, type TerminalFrame } from './terminalFrames.js';

/**
 * Terminal output transport: how bytes from a backend session reach a pane.
 *
 * Panes depend only on this interface. Output is delivered in order and exactly once per session.
 * The implementation is a per-session Tauri `Channel` of raw bytes (frame format in
 * `terminalFrames.ts`): the backend coalesces PTY reads, replays its bounded ring when a pane
 * attaches (from the stream position this transport already holds, so a re-attach never duplicates
 * or skips output), and reports `closed` after the final output. xterm decodes the bytes.
 */
export type TerminalOutputData = string | Uint8Array;

export interface TerminalTransportHandlers {
  /**
   * Output reached the pane. `written` must be called once the data was handed to the terminal (xterm's
   * write callback), or immediately when nothing renders it; only then is the position acknowledged to the
   * backend, so a busy terminal throttles the stream instead of queueing without bound.
   */
  output(data: TerminalOutputData, written: () => void): void;
  /** The backend reports a working directory (it loses to an in-band shell marker, which the pane decides). */
  cwd(cwd: string): void;
  /** The session ended. No more output follows. */
  exited(): void;
  /** Attaching or reading output failed; delivery for this subscription has stopped. */
  failed(error: unknown): void;
}

export interface TerminalSubscription {
  /** Ask for an immediate re-read. A no-op: the Channel is push-only. */
  refresh(): void;
  dispose(): void;
}

export interface TerminalTransport {
  /** Start delivering one session. Output the backend buffered while nobody was attached is replayed first. */
  subscribe(sessionId: string, handlers: TerminalTransportHandlers): TerminalSubscription;
  /** Forget everything held for a stopped session (stream position and subscription). */
  release(sessionId: string): void;
  dispose(): void;
}

export type TerminalTransportObserver = {
  /** The backend closed a session. `claimed` is true when a subscription also receives `exited()`. */
  sessionClosed(sessionId: string, claimed: boolean): void;
};

export type ChannelLike = { onmessage: (message: unknown) => void };

export type ChannelTransportOptions = {
  observer?: TerminalTransportObserver;
  listen?: <T>(event: string, handler: (event: { payload: T }) => void) => Promise<() => void>;
  createChannel?: () => ChannelLike;
  /** `owner` identifies this attach; detach and ack only act for the sink that owner installed. */
  attach?: (sessionId: string, fromOffset: number, channel: ChannelLike, owner: number) => Promise<unknown>;
  detach?: (sessionId: string, owner: number) => Promise<unknown>;
  ack?: (sessionId: string, offset: number, owner: number) => Promise<unknown>;
  onError?: (error: unknown) => void;
  /** Acknowledge after this many unacknowledged bytes... */
  ackBytes?: number;
  /** ...or after this long, whichever comes first. */
  ackDelayMs?: number;
  /** How long a `closed` event may wait for the in-band CLOSED frame before ending a claimed pane. */
  closeFallbackMs?: number;
};

type ClosedPayload = { sessionId: string; running?: boolean };

type Subscription = {
  owner: number;
  handlers: TerminalTransportHandlers;
  channel: ChannelLike;
  ended: boolean;
  disposed: boolean;
  fallback: ReturnType<typeof setTimeout> | null;
};

type Stream = {
  /** Next expected stream position: everything before it was delivered to a pane. */
  offset: number;
  /** Position the pane finished handing to its terminal (what may be acknowledged). */
  processed: number;
  ackOwner: number;
  acked: number;
  ackTimer: ReturnType<typeof setTimeout> | null;
  subscription: Subscription | null;
};

export const TERMINAL_CLOSED_EVENT = EVENTS.stackTerminalClosed;
const MAX_REMEMBERED_CLOSED = 256;
// Seeded so a reloaded module never reuses a token an older in-flight detach or ack still carries.
let ownerCounter = Math.floor(Math.random() * 2 ** 40);

const noop = () => {};

function gapMarker(lost: number): string {
  return `\r\n\x1b[2m[terminal output skipped: ${lost} bytes]\x1b[0m\r\n`;
}

export function createChannelTransport(options: ChannelTransportOptions = {}): TerminalTransport {
  const listen = options.listen ?? (listenHere as NonNullable<ChannelTransportOptions['listen']>);
  const createChannel = options.createChannel ?? (() => new Channel<unknown>() as unknown as ChannelLike);
  const attach =
    options.attach ??
    ((sessionId, fromOffset, channel, owner) =>
      invoke(IPC_COMMANDS.attachStackTerminalSession, { sessionId, fromOffset, owner, channel }));
  const detach =
    options.detach ?? ((sessionId, owner) => invoke(IPC_COMMANDS.detachStackTerminalSession, { sessionId, owner }));
  const ack =
    options.ack ?? ((sessionId, offset, owner) => invoke(IPC_COMMANDS.ackStackTerminalOutput, { sessionId, offset, owner }));
  const reportError = options.onError ?? ((error: unknown) => console.error('[jasonshell] terminal output handler failed', error));
  const ackBytes = options.ackBytes ?? 64 * 1024;
  const ackDelayMs = options.ackDelayMs ?? 50;
  const closeFallbackMs = options.closeFallbackMs ?? 300;
  const streams = new Map<string, Stream>();
  // Sessions the backend reported closed. Once closed (and drained) there is nothing left to attach to, so a
  // pane that returns to such a session ends as exited instead of failing on "session not found".
  // Bounded: the oldest entries are forgotten first.
  const closedSessions = new Set<string>();
  const rememberClosed = (sessionId: string) => {
    closedSessions.delete(sessionId);
    closedSessions.add(sessionId);
    if (closedSessions.size > MAX_REMEMBERED_CLOSED) {
      const oldest = closedSessions.values().next().value as string | undefined;
      if (oldest !== undefined) closedSessions.delete(oldest);
    }
  };
  let disposed = false;

  const streamFor = (sessionId: string): Stream => {
    let stream = streams.get(sessionId);
    if (!stream) {
      stream = { offset: 0, processed: 0, ackOwner: 0, acked: 0, ackTimer: null, subscription: null };
      streams.set(sessionId, stream);
    }
    return stream;
  };

  const flushAck = (sessionId: string, stream: Stream) => {
    if (stream.ackTimer !== null) {
      clearTimeout(stream.ackTimer);
      stream.ackTimer = null;
    }
    if (stream.processed <= stream.acked) return;
    stream.acked = stream.processed;
    void Promise.resolve(ack(sessionId, stream.processed, stream.ackOwner)).catch(noop);
  };

  const scheduleAck = (sessionId: string, stream: Stream) => {
    if (stream.processed - stream.acked >= ackBytes) {
      flushAck(sessionId, stream);
      return;
    }
    if (stream.ackTimer === null) stream.ackTimer = setTimeout(() => flushAck(sessionId, stream), ackDelayMs);
  };

  const stopSubscription = (subscription: Subscription) => {
    subscription.disposed = true;
    subscription.channel.onmessage = noop;
    if (subscription.fallback !== null) {
      clearTimeout(subscription.fallback);
      subscription.fallback = null;
    }
  };

  const finishSubscription = (sessionId: string, stream: Stream, subscription: Subscription) => {
    if (subscription.disposed || subscription.ended) return;
    subscription.ended = true;
    flushAck(sessionId, stream);
    try {
      subscription.handlers.exited();
    } catch (error) {
      reportError(error);
    }
  };

  /** Hands output to the pane; the position is acknowledged only once the pane reports it written. */
  const deliver = (sessionId: string, stream: Stream, subscription: Subscription, data: TerminalOutputData, end: number) => {
    let called = false;
    const written = () => {
      if (called) return;
      called = true;
      if (end > stream.processed) stream.processed = end;
      scheduleAck(sessionId, stream);
    };
    try {
      subscription.handlers.output(data, written);
    } catch (error) {
      // A throwing handler must not stall the Channel (Tauri only advances to the next message once
      // onmessage returned) nor strand the send window: report it, count the bytes as handled, go on.
      written();
      reportError(error);
    }
  };

  const dispatch = (sessionId: string, stream: Stream, subscription: Subscription, frame: TerminalFrame) => {
    switch (frame.kind) {
      case 'output': {
        let { offset, bytes } = frame;
        if (offset > stream.offset) {
          // Positions were skipped without a GAP frame: surface it rather than hiding a hole.
          deliver(sessionId, stream, subscription, gapMarker(offset - stream.offset), offset);
          stream.offset = offset;
        } else if (offset < stream.offset) {
          // A replay overlapping what the pane already has: deliver only the new tail.
          const skip = stream.offset - offset;
          if (skip >= bytes.length) return;
          bytes = bytes.subarray(skip);
          offset += skip;
        }
        stream.offset = offset + bytes.length;
        deliver(sessionId, stream, subscription, bytes, stream.offset);
        return;
      }
      case 'gap': {
        const end = frame.offset + frame.lost;
        if (end > stream.offset) {
          const lost = end - Math.max(frame.offset, stream.offset);
          stream.offset = end;
          deliver(sessionId, stream, subscription, gapMarker(lost), end);
        }
        return;
      }
      case 'cwd':
        if (frame.cwd) subscription.handlers.cwd(frame.cwd);
        return;
      case 'closed':
        finishSubscription(sessionId, stream, subscription);
        return;
    }
  };

  const onMessage = (sessionId: string, subscription: Subscription, payload: unknown) => {
    if (disposed || subscription.disposed || subscription.ended) return;
    const stream = streams.get(sessionId);
    if (!stream || stream.subscription !== subscription) return;
    const frame = parseTerminalFrame(payload);
    if (!frame) return;
    try {
      dispatch(sessionId, stream, subscription, frame);
    } catch (error) {
      reportError(error);
    }
  };

  const registrations: ListenerRegistration[] = [
    () =>
      listen<ClosedPayload>(TERMINAL_CLOSED_EVENT, (event) => {
        const sessionId = event.payload?.sessionId;
        if (disposed || !sessionId) return;
        rememberClosed(sessionId);
        const stream = streams.get(sessionId);
        const subscription = stream?.subscription ?? null;
        const claimed = Boolean(subscription && !subscription.disposed);
        options.observer?.sessionClosed(sessionId, claimed);
        // The in-band CLOSED frame ends the pane after the final output. The event can arrive first,
        // so it only arms a fallback for a channel that never delivers CLOSED.
        if (stream && subscription && claimed && !subscription.ended && subscription.fallback === null) {
          subscription.fallback = setTimeout(() => {
            subscription.fallback = null;
            finishSubscription(sessionId, stream, subscription);
          }, closeFallbackMs);
        }
      })
  ];
  const releaseListeners = subscribeAll(registrations, options.onError);

  return {
    subscribe(sessionId, handlers) {
      const stream = streamFor(sessionId);
      if (stream.subscription) stopSubscription(stream.subscription);
      const channel = createChannel();
      const owner = (ownerCounter += 1);
      const subscription: Subscription = { owner, handlers, channel, ended: false, disposed: false, fallback: null };
      stream.subscription = subscription;
      stream.ackOwner = owner;
      channel.onmessage = (payload) => onMessage(sessionId, subscription, payload);
      const dispose = () => {
        if (subscription.disposed) return;
        stopSubscription(subscription);
        if (stream.subscription === subscription) {
          stream.subscription = null;
          flushAck(sessionId, stream);
          if (!disposed) void Promise.resolve(detach(sessionId, owner)).catch(noop);
        }
      };
      // An exited session is still attachable (ring replay, then CLOSED). Only when the backend no longer
      // has it (stopped, drained, window reset) does a rejected attach mean "exited" rather than "failed".
      void Promise.resolve(attach(sessionId, stream.offset, channel, owner)).catch((error) => {
        if (subscription.disposed || subscription.ended) return;
        if (closedSessions.has(sessionId)) {
          finishSubscription(sessionId, stream, subscription);
          return;
        }
        subscription.ended = true;
        handlers.failed(error);
      });
      return {
        refresh: noop,
        dispose
      };
    },
    release(sessionId) {
      const stream = streams.get(sessionId);
      if (!stream) return;
      if (stream.subscription) stopSubscription(stream.subscription);
      if (stream.ackTimer !== null) clearTimeout(stream.ackTimer);
      streams.delete(sessionId);
      closedSessions.delete(sessionId);
    },
    dispose() {
      disposed = true;
      releaseListeners();
      for (const stream of streams.values()) {
        if (stream.subscription) stopSubscription(stream.subscription);
        if (stream.ackTimer !== null) clearTimeout(stream.ackTimer);
      }
      streams.clear();
    }
  };
}
