import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { UiStateClient, createIpcTransport, type UiStateSnapshot } from '../../src/lib/uiState';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { EMPTY_UI_STATE } from '../support/settingsFeed';
import { tauriMocks } from './setup';

// The renderer's UI-state client over the real IPC transport and the `ui-state` feed (first frame = current document).
// A feed that cannot deliver its first snapshot must neither hang the window nor stop the one-time migration.
const tauri = tauriMocks();
let feed: FakeStateFeed;
let migrations: Array<Record<string, unknown>>;

function seeded(): UiStateSnapshot {
  return { ...structuredClone(EMPTY_UI_STATE), revision: 1, initial: false, preferences: { revision: 1, value: { fontId: 'inter' } } } as unknown as UiStateSnapshot;
}

beforeEach(() => {
  resetStateFeedsForTests();
  migrations = [];
  feed = createFakeStateFeed({ 'ui-state': structuredClone(EMPTY_UI_STATE) });
  const server = feed.wrap(async (command: string, args?: Record<string, unknown>) => {
    if (command === 'migrate_ui_state_if_absent') {
      migrations.push((args as { request: Record<string, unknown> }).request);
      return { snapshot: seeded(), skipped: [] };
    }
    return undefined;
  }, 'top-bar');
  tauri.invoke.mockImplementation(server);
  vi.spyOn(console, 'warn').mockImplementation(() => undefined);
});
afterEach(() => {
  vi.useRealTimers();
  resetStateFeedsForTests();
});

const localCopy = () => ({ preferences: { fontId: 'inter' }, themes: null, launcherOrder: null, controlOrder: null, searchUsage: null, searchPanel: null });
const memoryStorage = () => ({ getItem: () => null, setItem: () => undefined });

async function client(delays: readonly number[]) {
  return new UiStateClient(await createIpcTransport(), memoryStorage as never, delays);
}

describe('first frame of the ui-state feed', () => {
  it('an error frame does not hang the window: loads are bounded, retried, and the migration still starts', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    feed.fail('ui-state', 'unavailable');
    const ui = await client([5, 5]);
    const stop = ui.start(localCopy);
    const settled = ui.whenSettled();
    // Each attempt waits at most 2 s for a snapshot the feed cannot produce; three attempts, then the cache is used.
    await vi.advanceTimersByTimeAsync(10_000);
    await settled;
    expect(migrations).toHaveLength(1);
    // Rust's answer to the migration is the first confirmed snapshot this window has.
    expect(ui.snapshot?.revision).toBe(1);
    expect(migrations[0]).toMatchObject({ preferences: { fontId: 'inter' } });
    // The retries share the window's one subscription (no subscribe storm), and its error frame was acknowledged.
    expect(feed.subscribeCalls.filter((call) => call.topic === 'ui-state')).toHaveLength(1);
    expect(feed.ackCalls.some((ack) => ack.topic === 'ui-state')).toBe(true);
    stop();
  });

  it('a first frame that never arrives is bounded too: the window settles and the migration starts', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    feed.hold('ui-state');
    const ui = await client([5]);
    const stop = ui.start(localCopy);
    const settled = ui.whenSettled();
    await vi.advanceTimersByTimeAsync(10_000);
    await settled;
    expect(migrations).toHaveLength(1);
    stop();
  });

  it('a feed that comes back is followed: the next snapshot is accepted and the migration only offers absent sections', async () => {
    feed.fail('ui-state', 'unavailable');
    const ui = await client([5]);
    const stop = ui.start(localCopy);
    await ui.whenSettled();
    feed.clearFailures();
    feed.publish('ui-state', seeded());
    await vi.waitFor(() => expect(ui.snapshot?.revision).toBe(1));
    expect(ui.section('preferences')?.value).toEqual({ fontId: 'inter' });
    stop();
  });

  it('a window that cannot subscribe (unauthorized) neither hangs nor retries the same refusal forever', async () => {
    const base = tauri.invoke.getMockImplementation()!;
    tauri.invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === 'subscribe_state') throw Object.assign(new Error('Unauthorized caller'), { code: 'unauthorized' });
      return base(command, args);
    });
    const ui = await client([5]);
    const stop = ui.start(localCopy);
    await ui.whenSettled();
    expect(migrations).toHaveLength(1);
    stop();
  });
});
