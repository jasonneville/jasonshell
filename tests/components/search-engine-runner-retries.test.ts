// Search audit FE-07 (Lane D): retry timers of the top-bar SearchEngineRunner. Fake timers; `searchEngine` (the IPC call) is mocked,
// everything else is the production runner. Contract: never re-issue the in-flight request while progress keeps arriving; retry
// once after >= ~600 ms of silence; cache-warm retries back off exponentially to a cap with a bounded attempt count.
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const engine = vi.hoisted(() => ({ calls: [] as Array<{ query: string; sequence: number; at: number }>, impl: null as null | ((request: { query: string; sequence: number }) => Promise<unknown>) }));
vi.mock('../../src/lib/searchEngine', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../../src/lib/searchEngine')>();
  return {
    ...actual,
    searchEngine: vi.fn((request: { query: string; sequence: number }) => {
      engine.calls.push({ query: request.query, sequence: request.sequence, at: Date.now() });
      return engine.impl!(request);
    })
  };
});

import { SearchEngineRunner, type SearchEngineHost } from '../../src/features/top-bar/topBarSearchEngine';

const generatedAt = '2026-11-23T10:00:00.000Z';
const SEARCHING = 'Searching local providers...';

function makeHost(query: string): SearchEngineHost {
  const host: SearchEngineHost = {
    query, results: [], resultsQuery: '', resultsSequence: 0, scope: null, status: 'Searching...', selectedIndex: 0,
    presentation: 'centered', chosenRow: null, openWindows: [],
    setResults(results, resultsQuery) { host.results = results; host.resultsQuery = resultsQuery; },
    currentPayload: () => ({ query: host.query, results: host.results, selectedIndex: host.selectedIndex, statusMessage: host.status, presentation: host.presentation }),
    queuePublish: vi.fn()
  };
  return host;
}

const progress = (runner: SearchEngineRunner, query: string) => runner.applyProgress({
  query, sequence: runner.queries.currentSequence(), phase: 'local', results: [], statusMessage: SEARCHING, generatedAt
} as never);

beforeEach(() => { engine.calls.length = 0; engine.impl = () => new Promise(() => undefined); vi.useFakeTimers(); });
afterEach(() => { vi.useRealTimers(); });

function startTyping(query = 'git') {
  const host = makeHost(query);
  const runner = new SearchEngineRunner(host);
  runner.startImmediate(runner.queries.next(query));
  expect(engine.calls).toHaveLength(1);
  return { host, runner };
}

it('FE-07: no new request at 180 ms while the in-flight sequence keeps receiving progress', async () => {
  const { runner } = startTyping();
  // Progress every 100 ms for 3 s: crosses the old 180 ms freshness retry and every 220 ms cache-retry slot.
  for (let elapsed = 0; elapsed < 3_000; elapsed += 100) {
    await vi.advanceTimersByTimeAsync(100);
    progress(runner, 'git');
    expect(engine.calls, `re-issued at ${elapsed + 100} ms despite progress`).toHaveLength(1);
  }
});

it('FE-07: a request with no progress at all is not re-issued before ~600 ms, then retried exactly once', async () => {
  startTyping();
  await vi.advanceTimersByTimeAsync(180);
  expect(engine.calls).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(400);
  expect(engine.calls, 'still inside the silence window at 580 ms').toHaveLength(1);
  await vi.advanceTimersByTimeAsync(100);
  expect(engine.calls).toHaveLength(2);
  expect(engine.calls[1].sequence).toBeGreaterThan(engine.calls[0].sequence);
  await vi.advanceTimersByTimeAsync(20_000);
  expect(engine.calls, 'one retry per query, not a retry loop').toHaveLength(2);
});

it('FE-07: the silence window restarts at every progress event, then one retry follows ~600 ms after the last one', async () => {
  const { runner } = startTyping();
  await vi.advanceTimersByTimeAsync(500);
  progress(runner, 'git');
  await vi.advanceTimersByTimeAsync(500);
  expect(engine.calls, '500 ms after progress is still inside the window').toHaveLength(1);
  await vi.advanceTimersByTimeAsync(200);
  expect(engine.calls).toHaveLength(2);
});

it('FE-07: cache-warm retries back off exponentially to a cap, with a bounded attempt count', async () => {
  engine.impl = async (request) => ({
    query: request.query, sequence: request.sequence, results: [], health: [], generatedAt,
    providerTimings: [{ providerId: 'apps', cache: 'miss', durationMs: 1 }]
  });
  const host = makeHost('git');
  const runner = new SearchEngineRunner(host);
  runner.schedule('git');
  await vi.advanceTimersByTimeAsync(120_000);
  const gaps = engine.calls.slice(1).map((call, index) => call.at - engine.calls[index].at);
  expect(engine.calls.length, 'retries happen').toBeGreaterThanOrEqual(4);
  expect(engine.calls.length, 'attempts are capped (1 + at most 8 retries)').toBeLessThanOrEqual(9);
  expect(gaps[1], 'second delay is ~double the first').toBeGreaterThanOrEqual(gaps[0] * 1.8);
  for (let i = 1; i < gaps.length; i += 1) expect(gaps[i], `delay ${i} never shrinks`).toBeGreaterThanOrEqual(gaps[i - 1]);
  expect(Math.max(...gaps), 'delay is capped').toBeLessThanOrEqual(2_000);
  expect(gaps[gaps.length - 1], 'reaches the cap region').toBeGreaterThan(gaps[0] * 3);
});
