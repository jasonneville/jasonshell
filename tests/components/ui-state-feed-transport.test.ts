import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { createIpcTransport } from '../../src/lib/uiState';

// The ui-state transport after the move to the feed: `load(newerThan)` after a lost compare-and-swap waits at most 2 s
// for the newer snapshot Rust already notified, then hands back what the feed holds. It never hangs and never throws
// for "nothing newer".
const tauri = tauriMocks();
let server: FakeStateFeed;
const doc = (revision: number) => ({
  revision, readOnly: false, error: null, initial: revision === 0,
  preferences: { revision, value: null }, themes: { revision: 0, value: null }, launcherOrder: { revision: 0, value: null },
  controlOrder: { revision: 0, value: null }, searchUsage: { revision: 0, value: null }, searchPanel: { revision: 0, value: null }
});

function connect(label = 'top-bar', windows?: Record<string, readonly string[]>) {
  server = createFakeStateFeed({ 'ui-state': doc(5) }, { windows });
  tauri.invoke.mockImplementation(server.wrap(async () => undefined, label));
}

beforeEach(() => { resetStateFeedsForTests(); connect(); });
afterEach(() => { vi.useRealTimers(); resetStateFeedsForTests(); });

describe('ui-state transport over the feed', () => {
  it('load() without a held revision returns the feed\'s current snapshot, with no pull command', async () => {
    const transport = await createIpcTransport();
    await expect(transport.load()).resolves.toMatchObject({ revision: 5 });
    expect(tauri.invoke.mock.calls.map((call) => call[0])).not.toContain('load_ui_state');
  });

  it('a reload after a lost CAS returns the newer snapshot as soon as it arrives, well before the bound', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    const transport = await createIpcTransport();
    await vi.advanceTimersByTimeAsync(0);
    const pending = transport.load(5);
    await vi.advanceTimersByTimeAsync(300);
    server.publish('ui-state', doc(6));
    await vi.advanceTimersByTimeAsync(0);
    await expect(pending).resolves.toMatchObject({ revision: 6 });
  });

  it('with nothing newer it resolves with the held snapshot at the 2 s bound, not before and not never', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    const transport = await createIpcTransport();
    await vi.advanceTimersByTimeAsync(0);
    let settled: unknown = null;
    void transport.load(5).then((snapshot) => { settled = snapshot; });
    await vi.advanceTimersByTimeAsync(1_990);
    expect(settled).toBeNull();
    await vi.advanceTimersByTimeAsync(20);
    expect(settled).toMatchObject({ revision: 5 });
  });

  it('a window that cannot subscribe rejects instead of hanging, and holds no timer', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'Date'] });
    connect('snip-overlay-1', { 'ui-state': ['top-bar'] });
    const transport = await createIpcTransport();
    const outcome = transport.load().then(() => 'resolved', () => 'rejected');
    await vi.advanceTimersByTimeAsync(10_000);
    await expect(outcome).resolves.toBe('rejected');
    expect(vi.getTimerCount()).toBe(0);
  });

  it('each load releases its subscription reference: a second load does not leak a subscriber', async () => {
    const transport = await createIpcTransport();
    await transport.load();
    await transport.load();
    await vi.waitFor(() => expect(server.subscribers('ui-state')).toEqual([]));
  });
});
