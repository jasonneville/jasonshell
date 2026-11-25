import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';
// RED until src/lib/stateFeed.svelte.ts exists (contract: item7-contract.md section 8).
import { resetStateFeedsForTests, stateFeed } from '../../src/lib/stateFeed.svelte';

type Audio = { masterVolumePercent: number };
const audio = (value: number): Audio => ({ masterVolumePercent: value });

let server: FakeStateFeed;
const tauri = tauriMocks();

const subscribeCalls = () => tauri.invoke.mock.calls.filter((call) => call[0] === 'subscribe_state');
const unsubscribeCalls = () => tauri.invoke.mock.calls.filter((call) => call[0] === 'unsubscribe_state');
const ackCalls = () => tauri.invoke.mock.calls.filter((call) => call[0] === 'ack_state');
const settle = async () => { for (let turn = 0; turn < 8; turn += 1) await Promise.resolve(); };

function connect(label = 'audio-panel', initial: Record<string, unknown> = { audio: audio(40) }, windows?: Record<string, readonly string[]>) {
  server = createFakeStateFeed(initial, { windows });
  tauri.invoke.mockImplementation(server.wrap(async () => undefined, label));
}

beforeEach(() => {
  resetStateFeedsForTests();
  connect();
});
afterEach(() => resetStateFeedsForTests());

describe('lifecycle and first snapshot', () => {
  it('does nothing until started: no IPC and no timers', async () => {
    vi.useFakeTimers();
    const feed = stateFeed('audio');
    await vi.advanceTimersByTimeAsync(120_000);
    expect(tauri.invoke).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
    expect(feed.status).toBe('idle');
    expect(feed.value).toBeUndefined();
    expect(feed.stale).toBe(false);
    expect(feed.error).toBeNull();
    expect(feed.key).toBeNull();
  });

  it('start subscribes once with a nonzero owner and a channel; the first frame is the current state, no event needed', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    const second = feed.start();
    expect(feed.status).toBe('connecting');
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    expect(subscribeCalls()).toHaveLength(1);
    const [, args] = subscribeCalls()[0] as [string, { topic: string; owner: number; channel: { onmessage: unknown } }];
    expect(args.topic).toBe('audio');
    expect(args.owner).toBeGreaterThan(0);
    expect(typeof args.channel.onmessage).toBe('function');
    expect(feed.status).toBe('live');
    expect(feed.stale).toBe(false);
    expect(feed.error).toBeNull();
    expect(feed.key).toEqual({ epoch: 1, version: 0 });
    release();
    second();
  });

  it('exposes later server changes as new values and acks each applied frame with its key, in order', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    for (const volume of [41, 42, 43]) {
      server.publish('audio', audio(volume));
      await vi.waitFor(() => expect(feed.value).toEqual(audio(volume)));
    }
    const acked = ackCalls().map(([, args]) => [(args as { epoch: number }).epoch, (args as { version: number }).version]);
    expect(acked).toEqual([[1, 0], [1, 1], [1, 2], [1, 3]]);
    expect(server.ackCalls.every((call) => call.topic === 'audio')).toBe(true);
    release();
  });

  it('next() resolves with the next accepted snapshot', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.status).toBe('live'));
    const pending = feed.next();
    server.publish('audio', audio(77));
    await expect(pending).resolves.toEqual(audio(77));
    release();
  });

  it('onSnapshot listeners see every applied frame once; a throwing listener never stalls the feed', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined);
    const feed = stateFeed('audio');
    const seen: number[] = [];
    feed.onSnapshot(() => { throw new Error('listener bug'); });
    const stop = feed.onSnapshot((value) => seen.push((value as Audio).masterVolumePercent));
    const release = feed.start();
    await vi.waitFor(() => expect(seen).toEqual([40]));
    server.publish('audio', audio(41));
    await vi.waitFor(() => expect(seen).toEqual([40, 41]));
    expect(ackCalls()).toHaveLength(2);
    stop();
    server.publish('audio', audio(42));
    await vi.waitFor(() => expect(feed.value).toEqual(audio(42)));
    expect(seen).toEqual([40, 41]);
    release();
  });
});

describe('ordering: stale, duplicate and foreign frames are dropped', () => {
  async function live() {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.status).toBe('live'));
    server.publish('audio', audio(41));
    server.publish('audio', audio(42));
    await vi.waitFor(() => expect(feed.value).toEqual(audio(42)));
    return { feed, release, key: feed.key! };
  }

  it('drops a frame older than the last accepted one and a duplicate of it, without acking either', async () => {
    const { feed, release, key } = await live();
    const acks = ackCalls().length;
    server.pushRaw('audio', { kind: 'snapshot', epoch: key.epoch, version: key.version - 1, payload: audio(1) } as never, 'audio-panel');
    server.pushRaw('audio', { kind: 'snapshot', epoch: key.epoch, version: key.version, payload: audio(2) } as never, 'audio-panel');
    await settle();
    expect(feed.value).toEqual(audio(42));
    expect(feed.key).toEqual(key);
    expect(ackCalls()).toHaveLength(acks);
    release();
  });

  it('accepts a newer epoch even when its version is lower, then drops the old epoch', async () => {
    const { feed, release } = await live();
    server.resetEpoch('audio', audio(5));
    await vi.waitFor(() => expect(feed.value).toEqual(audio(5)));
    expect(feed.key).toEqual({ epoch: 2, version: 0 });
    server.pushRaw('audio', { kind: 'snapshot', epoch: 1, version: 999, payload: audio(6) } as never, 'audio-panel');
    await settle();
    expect(feed.value).toEqual(audio(5));
    release();
  });

  it('ignores frames of another owner, another topic and unknown kinds, and stays live', async () => {
    const { feed, release } = await live();
    const owner = server.owner('audio', 'audio-panel')!;
    server.pushRaw('audio', { kind: 'snapshot', owner: owner + 1, epoch: 1, version: 500, payload: audio(9) } as never, 'audio-panel');
    server.pushRaw('audio', { kind: 'snapshot', topic: 'tray-icons', epoch: 1, version: 501, payload: audio(9) } as never, 'audio-panel');
    server.pushRaw('audio', { kind: 'bogus', version: 502 } as never, 'audio-panel');
    await settle();
    expect(feed.value).toEqual(audio(42));
    expect(feed.status).toBe('live');
    expect(feed.error).toBeNull();
    server.publish('audio', audio(43));
    await vi.waitFor(() => expect(feed.value).toEqual(audio(43)));
    release();
  });
});

describe('error and closed frames', () => {
  it('an error frame keeps the last value, marks it stale with the code, acks it, and the next snapshot recovers', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    server.fail('audio', 'unavailable');
    await vi.waitFor(() => expect(feed.error).toEqual({ code: 'unavailable' }));
    expect(feed.value).toEqual(audio(40));
    expect(feed.stale).toBe(true);
    expect(ackCalls()).toHaveLength(2); // the snapshot and the error frame, so the server window frees
    server.fail('audio', null);
    server.publish('audio', audio(44));
    await vi.waitFor(() => expect(feed.value).toEqual(audio(44)));
    expect(feed.error).toBeNull();
    expect(feed.stale).toBe(false);
    release();
  });

  it('closed(shutdown) is terminal: no resubscribe, value kept stale', async () => {
    vi.useFakeTimers();
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.advanceTimersByTimeAsync(0);
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    server.close('audio', 'shutdown');
    await vi.advanceTimersByTimeAsync(60_000);
    expect(feed.status).toBe('closed');
    expect(feed.stale).toBe(true);
    expect(feed.value).toEqual(audio(40));
    expect(subscribeCalls()).toHaveLength(1);
    expect(vi.getTimerCount()).toBe(0);
    release();
  });

  it('closed(stalled) resubscribes with a higher owner after the first backoff step and recovers', async () => {
    vi.useFakeTimers();
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.advanceTimersByTimeAsync(0);
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    const firstOwner = server.owner('audio', 'audio-panel')!;
    server.close('audio', 'stalled');
    await vi.advanceTimersByTimeAsync(0);
    expect(feed.stale).toBe(true);
    expect(feed.status).not.toBe('live');
    await vi.advanceTimersByTimeAsync(49);
    expect(subscribeCalls()).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(subscribeCalls()).toHaveLength(2);
    expect(server.owner('audio', 'audio-panel')).toBeGreaterThan(firstOwner);
    server.publish('audio', audio(45));
    await vi.waitFor(() => expect(feed.value).toEqual(audio(45)));
    expect(feed.status).toBe('live');
    expect(feed.stale).toBe(false);
    release();
  });

  it('closed(superseded) means another subscriber took over this window and topic: error, no retry', async () => {
    vi.useFakeTimers();
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.advanceTimersByTimeAsync(0);
    await vi.waitFor(() => expect(feed.status).toBe('live'));
    server.pushRaw('audio', { kind: 'closed', reason: 'superseded' } as never, 'audio-panel');
    await vi.advanceTimersByTimeAsync(60_000);
    expect(feed.status).toBe('error');
    expect(feed.error).toEqual({ code: 'superseded' });
    expect(subscribeCalls()).toHaveLength(1);
    release();
  });
});

describe('subscribe failures', () => {
  it('an unauthorised window gets a terminal error, one attempt, no timers', async () => {
    vi.useFakeTimers();
    connect('search-panel', { audio: audio(1) }, { audio: ['audio-panel'] });
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.advanceTimersByTimeAsync(120_000);
    expect(feed.status).toBe('error');
    expect(feed.error).toEqual({ code: 'unauthorized' });
    expect(feed.value).toBeUndefined();
    expect(subscribeCalls()).toHaveLength(1);
    expect(vi.getTimerCount()).toBe(0);
    release();
  });

  it('a transient failure retries with bounded backoff (50, 200, 1000, 5000 ms) then reports subscribe_failed', async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation(async (command: string) => {
      if (command === 'subscribe_state') throw Object.assign(new Error('busy'), { code: 'busy' });
      return undefined;
    });
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.advanceTimersByTimeAsync(0);
    expect(subscribeCalls()).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(50);
    expect(subscribeCalls()).toHaveLength(2);
    await vi.advanceTimersByTimeAsync(200);
    expect(subscribeCalls()).toHaveLength(3);
    await vi.advanceTimersByTimeAsync(1000);
    expect(subscribeCalls()).toHaveLength(4);
    await vi.advanceTimersByTimeAsync(5000);
    expect(subscribeCalls()).toHaveLength(5);
    await vi.advanceTimersByTimeAsync(600_000);
    expect(subscribeCalls()).toHaveLength(5);
    expect(feed.status).toBe('error');
    expect(feed.error).toEqual({ code: 'subscribe_failed' });
    expect(vi.getTimerCount()).toBe(0);
    release();
  });

  it('every retry uses a new, higher owner token', async () => {
    vi.useFakeTimers();
    tauri.invoke.mockImplementation(async (command: string) => {
      if (command === 'subscribe_state') throw Object.assign(new Error('busy'), { code: 'busy' });
      return undefined;
    });
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.advanceTimersByTimeAsync(1_000);
    const owners = subscribeCalls().map(([, args]) => (args as { owner: number }).owner);
    expect(owners.length).toBeGreaterThanOrEqual(3);
    expect(owners).toEqual([...owners].sort((a, b) => a - b));
    expect(new Set(owners).size).toBe(owners.length);
    release();
  });
});

describe('release, remount and leaks', () => {
  it('is reference counted: only the last release unsubscribes, with the owner, once; release is idempotent', async () => {
    const feed = stateFeed('audio');
    const first = feed.start();
    const second = feed.start();
    await vi.waitFor(() => expect(feed.status).toBe('live'));
    const owner = server.owner('audio', 'audio-panel');
    first();
    first();
    await settle();
    expect(unsubscribeCalls()).toHaveLength(0);
    expect(feed.status).toBe('live');
    second();
    second();
    await settle();
    expect(unsubscribeCalls()).toHaveLength(1);
    expect(unsubscribeCalls()[0][1]).toEqual({ topic: 'audio', owner });
    expect(server.subscribers('audio')).toEqual([]);
    expect(feed.status).toBe('idle');
    expect(feed.stale).toBe(true);
    expect(feed.value).toEqual(audio(40));
  });

  it('ignores late frames after release: no state change, no ack', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.status).toBe('live'));
    const channel = (subscribeCalls()[0][1] as { channel: { onmessage: (message: unknown) => void } }).channel;
    release();
    await settle();
    const acks = ackCalls().length;
    channel.onmessage({ kind: 'snapshot', topic: 'audio', owner: 1, epoch: 1, version: 50, payload: audio(99) });
    await settle();
    expect(feed.value).toEqual(audio(40));
    expect(ackCalls()).toHaveLength(acks);
  });

  it('remount subscribes again with a higher owner, keeps the last value as stale until the first new snapshot', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.status).toBe('live'));
    const firstOwner = server.owner('audio', 'audio-panel')!;
    release();
    await settle();
    server.publish('audio', audio(60)); // changed while nobody listened
    const again = feed.start();
    expect(feed.status).toBe('connecting');
    expect(feed.stale).toBe(true);
    expect(feed.value).toEqual(audio(40));
    await vi.waitFor(() => expect(feed.value).toEqual(audio(60)));
    expect(feed.stale).toBe(false);
    expect(server.owner('audio', 'audio-panel')).toBeGreaterThan(firstOwner);
    expect(feed.key).toEqual({ epoch: 1, version: 1 });
    again();
  });

  it('a release while the subscribe call is still in flight unsubscribes as soon as it lands and never applies frames', async () => {
    let land!: () => void;
    const gate = new Promise<void>((resolve) => { land = resolve; });
    tauri.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === 'subscribe_state') { await gate; return server.invoke(command, args ?? {}, 'audio-panel'); }
      return server.handles(command) ? server.invoke(command, args ?? {}, 'audio-panel') : undefined;
    });
    const feed = stateFeed('audio');
    const release = feed.start();
    release();
    land();
    await vi.waitFor(() => expect(unsubscribeCalls()).toHaveLength(1));
    expect(feed.value).toBeUndefined();
    expect(ackCalls()).toHaveLength(0);
    expect(server.subscribers('audio')).toEqual([]);
  });

  it('leaves no timers behind when released during a pending backoff, and never resubscribes afterwards', async () => {
    vi.useFakeTimers();
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.advanceTimersByTimeAsync(0);
    await vi.waitFor(() => expect(feed.status).toBe('live'));
    server.close('audio', 'revoked');
    await vi.advanceTimersByTimeAsync(10);
    expect(vi.getTimerCount()).toBeGreaterThan(0);
    release();
    expect(vi.getTimerCount()).toBe(0);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(subscribeCalls()).toHaveLength(1);
  });

  it('a feed that was started and released holds nothing: no timers and no listener leaks across 50 mount cycles', async () => {
    vi.useFakeTimers();
    const feed = stateFeed('audio');
    for (let cycle = 0; cycle < 50; cycle += 1) {
      const release = feed.start();
      await vi.advanceTimersByTimeAsync(0);
      release();
      await vi.advanceTimersByTimeAsync(0);
    }
    expect(vi.getTimerCount()).toBe(0);
    expect(server.subscribers('audio')).toEqual([]);
    const owners = subscribeCalls().map(([, args]) => (args as { owner: number }).owner);
    expect(new Set(owners).size).toBe(owners.length);
  });
});

describe('two windows', () => {
  it('two windows of one topic apply the same key sequence; releasing one leaves the other untouched', async () => {
    server = createFakeStateFeed({ 'taskbar-windows': { windows: [] } });
    const open = (label: string) => stateFeed('taskbar-windows', {
      invoke: (async (command: string, args: Record<string, unknown>) => server.invoke(command, args, label)) as never,
      createChannel: () => ({ onmessage: () => undefined }) as never
    });
    const bottom = open('bottom-bar');
    const top = open('top-bar');
    const keys = { bottom: [] as string[], top: [] as string[] };
    bottom.onSnapshot((value) => keys.bottom.push(JSON.stringify([bottom.key, value])));
    top.onSnapshot((value) => keys.top.push(JSON.stringify([top.key, value])));
    const releaseBottom = bottom.start();
    const releaseTop = top.start();
    const reached = (version: number) => vi.waitFor(() => {
      expect(top.key?.version).toBe(version);
      expect(bottom.key?.version).toBe(version);
    });
    await reached(0);
    for (const [index, title] of ['a', 'b', 'c'].entries()) {
      server.publish('taskbar-windows', { windows: [title] });
      await reached(index + 1);
    }
    expect(top.value).toEqual({ windows: ['c'] });
    expect(bottom.value).toEqual({ windows: ['c'] });
    expect(keys.top).toHaveLength(4);
    expect(keys.top).toEqual(keys.bottom);
    releaseTop();
    await settle();
    expect(server.subscribers('taskbar-windows').map((sub) => sub.label)).toEqual(['bottom-bar']);
    server.publish('taskbar-windows', { windows: ['d'] });
    await vi.waitFor(() => expect(bottom.value).toEqual({ windows: ['d'] }));
    expect(top.value).toEqual({ windows: ['c'] });
    releaseBottom();
  });
});

describe('refresh(): a read Rust made after the call', () => {
  it('resolves with the state Rust holds now, resubscribing with a higher owner and no unsubscribe', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    const firstOwner = server.owner('audio', 'audio-panel')!;
    // Rust changed without the held value hearing about it yet (no frame was sent): only a fresh read can know.
    server.project('audio', () => audio(77));
    const read = await feed.refresh();
    expect(read).toEqual(audio(77));
    expect(feed.value).toEqual(audio(77));
    expect(subscribeCalls()).toHaveLength(2);
    expect(server.owner('audio', 'audio-panel')).toBeGreaterThan(firstOwner);
    // The new subscribe supersedes the old owner in Rust: no unsubscribe, and the old owner's closed frame is ignored.
    expect(unsubscribeCalls()).toHaveLength(0);
    await settle();
    expect(feed.status).toBe('live');
    expect(feed.error).toBeNull();
    release();
  });

  it('rejects when the feed is not started', async () => {
    const feed = stateFeed('audio');
    await expect(feed.refresh()).rejects.toThrow(/not started/);
    expect(tauri.invoke).not.toHaveBeenCalled();
  });

  it('rejects instead of hanging when the fresh subscription reports an error first', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    server.fail('audio', 'unavailable');
    await settle();
    server.clearFailures();
    server.fail('audio', 'failed');
    await expect(feed.refresh()).rejects.toThrow(/failed/);
    release();
  });

  it('rejects when the feed is released while the read is pending', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    server.hold('audio');
    const read = feed.refresh();
    const outcome = expect(read).rejects.toThrow(/released/);
    release();
    await outcome;
  });
});

describe('discard(): a payload that must not outlive its surface', () => {
  it('forgets the held value, key and error once released, so a remount starts empty', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    release();
    await settle();
    expect(feed.stale).toBe(true);
    feed.discard();
    expect(feed.value).toBeUndefined();
    expect(feed.key).toBeNull();
    expect(feed.error).toBeNull();
    expect(feed.stale).toBe(false);
    const again = feed.start();
    expect(feed.value).toBeUndefined();
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    again();
  });

  it('does nothing while the feed is started', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    feed.discard();
    expect(feed.value).toEqual(audio(40));
    expect(feed.key).toEqual({ epoch: 1, version: 0 });
    release();
  });
});

describe('owner tokens across document reloads', () => {
  it('a reloaded document of the same window starts above every owner the previous one used', async () => {
    const origin = Object.getOwnPropertyDescriptor(performance, 'timeOrigin');
    const load = async (timeOrigin: number) => {
      vi.resetModules();
      Object.defineProperty(performance, 'timeOrigin', { configurable: true, value: timeOrigin });
      return import('../../src/lib/stateFeed.svelte');
    };
    try {
      const start = 1_800_000_000_000;
      const before = await load(start);
      before.resetStateFeedsForTests();
      const first = before.stateFeed('audio');
      const keepA = first.start();
      await vi.waitFor(() => expect(first.value).toEqual(audio(40)));
      // The previous document churned through several subscriptions (retries, refreshes) before it was torn down.
      for (let index = 0; index < 3; index += 1) await first.refresh();
      const lastOwner = server.owner('audio', 'audio-panel')!;
      // The window reloads without Rust seeing an unsubscribe: Rust still holds the old document's live owner.
      const after = await load(start + 5);
      after.resetStateFeedsForTests();
      const second = after.stateFeed('audio');
      const keepB = second.start();
      await vi.waitFor(() => expect(second.value).toEqual(audio(40)));
      expect(server.owner('audio', 'audio-panel')).toBeGreaterThan(lastOwner);
      expect(second.error, 'Rust refused the reloaded owner as stale').toBeNull();
      expect(second.status).toBe('live');
      keepB();
      keepA();
    } finally {
      if (origin) Object.defineProperty(performance, 'timeOrigin', origin);
      else Reflect.deleteProperty(performance, 'timeOrigin');
      vi.resetModules();
    }
  });
});

describe('refresh(): callers arriving during a resubscribe', () => {
  it('share one follow-up resubscribe, and each gets a read taken after its own call', async () => {
    const feed = stateFeed('audio');
    const release = feed.start();
    await vi.waitFor(() => expect(feed.value).toEqual(audio(40)));
    server.hold('audio');
    const first = feed.refresh();
    const second = feed.refresh();
    const third = feed.refresh();
    expect(subscribeCalls()).toHaveLength(2); // only the first resubscribed so far
    server.project('audio', () => audio(50));
    server.release('audio');
    await first;
    server.project('audio', () => audio(60));
    expect(await second).toEqual(audio(60));
    expect(await third).toEqual(audio(60));
    expect(subscribeCalls()).toHaveLength(3); // one shared follow-up, not two
    release();
  });
});
