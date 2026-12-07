// Search audit SB-11 / FE-08 (Lane F2), RED until implemented. Thin final response: when Rust already delivered the rows in the
// Complete progress event, the `search_engine` response carries `resultsDelivered: true` and `results: []`. The runner must end with the
// SAME final rows (from the Complete progress payload), never wipe them with the empty array, and still handle the response-only path.
import { afterEach, beforeEach, expect, it, vi } from 'vitest';

const engine = vi.hoisted(() => ({ impl: null as null | ((request: { query: string; sequence: number }) => Promise<unknown>) }));
vi.mock('../../src/lib/searchEngine', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../../src/lib/searchEngine')>();
  return { ...actual, searchEngine: vi.fn((request: { query: string; sequence: number }) => engine.impl!(request)) };
});

import { SearchEngineRunner, type SearchEngineHost } from '../../src/features/top-bar/topBarSearchEngine';

const generatedAt = '2026-11-23T10:00:00.000Z';
const result = (name: string) => ({
  id: `file:${name}`, providerId: 'everything', kind: 'file', title: name, subtitle: `C:\data\${name}`, path: `C:\data\${name}`,
  action: { kind: 'openFile', path: `C:\data\${name}` }, terms: [], aliases: [], score: 100, matchReason: 'prefix', recordKey: `rk:${name}`
});
const ROWS = ['alpha', 'bravo', 'charlie'].map(result);

function makeHost(query: string) {
  const published: Array<Record<string, any>> = [];
  const host: SearchEngineHost = {
    query, results: [], resultsQuery: '', resultsSequence: 0, scope: null, status: 'Searching...', selectedIndex: 0,
    presentation: 'centered', chosenRow: null, openWindows: [],
    setResults(results, resultsQuery) { host.results = results; host.resultsQuery = resultsQuery; },
    currentPayload: () => ({ query: host.query, results: host.results, selectedIndex: host.selectedIndex, statusMessage: host.status, presentation: host.presentation }),
    queuePublish: vi.fn((payload) => { published.push(payload ?? host.currentPayload()); })
  };
  return { host, published };
}
const thin = (request: { query: string; sequence: number }, extra: Record<string, unknown> = {}) =>
  ({ query: request.query, sequence: request.sequence, results: [], resultsDelivered: true, providerTimings: [], health: [], generatedAt, ...extra });
const complete = (runner: SearchEngineRunner, query: string, sequence: number) => runner.applyProgress({
  query, sequence, phase: 'complete', results: ROWS as never, providerTimings: [], statusMessage: 'Showing search results', generatedAt
} as never);

beforeEach(() => { engine.impl = () => new Promise(() => undefined); });
afterEach(() => { vi.useRealTimers(); });

it('Complete progress + thin response (resultsDelivered, empty results): final rows are the progress rows and are never emptied', async () => {
  const { host, published } = makeHost('a');
  const runner = new SearchEngineRunner(host);
  const request = runner.queries.next('a');
  let answer!: (response: unknown) => void;
  engine.impl = () => new Promise((resolve) => { answer = resolve; });
  const loading = runner.load(request);
  complete(runner, 'a', request.sequence);
  expect(host.results.map((r) => r.id)).toEqual(ROWS.map((r) => r.id));
  answer(thin(request));
  await loading;
  expect(host.results.map((r) => r.id), 'rows survive the thin response').toEqual(ROWS.map((r) => r.id));
  expect(host.resultsQuery).toBe('a');
  expect(host.resultsSequence).toBe(request.sequence);
  expect(published.every((payload) => payload.results.length === ROWS.length || payload.results.length === 0 && payload.phase === 'typing')).toBe(true);
  expect(published.at(-1)).toMatchObject({ phase: 'complete', sequence: request.sequence });
  expect(published.at(-1)!.results).toHaveLength(ROWS.length);
});

it('a thin response that arrives before its Complete progress event never blanks the list; the late progress then supplies the rows', async () => {
  const { host } = makeHost('a');
  const runner = new SearchEngineRunner(host);
  const request = runner.queries.next('a');
  host.setResults(ROWS.slice(0, 1) as never, 'a');
  engine.impl = async () => thin(request);
  await runner.load(request);
  expect(host.results.length, 'empty thin results must not replace rows').toBeGreaterThan(0);
  complete(runner, 'a', request.sequence);
  expect(host.results.map((r) => r.id)).toEqual(ROWS.map((r) => r.id));
});

it('response-only path (no progress events): a full response without resultsDelivered still applies its rows', async () => {
  const { host, published } = makeHost('a');
  const runner = new SearchEngineRunner(host);
  const request = runner.queries.next('a');
  engine.impl = async () => ({ query: 'a', sequence: request.sequence, results: ROWS, providerTimings: [], health: [], generatedAt });
  await runner.load(request);
  expect(host.results.map((r) => r.id)).toEqual(ROWS.map((r) => r.id));
  expect(published.at(-1)).toMatchObject({ phase: 'complete', sequence: request.sequence });
});

it('a genuinely empty final result (resultsDelivered false, no rows) still shows the empty state', async () => {
  const { host } = makeHost('zzz');
  const runner = new SearchEngineRunner(host);
  const request = runner.queries.next('zzz');
  host.setResults(ROWS as never, 'zzz');
  engine.impl = async () => ({ query: 'zzz', sequence: request.sequence, results: [], providerTimings: [], health: [], generatedAt });
  await runner.load(request);
  expect(host.results).toEqual([]);
});

it('a superseded thin response applies nothing', async () => {
  const { host, published } = makeHost('a');
  const runner = new SearchEngineRunner(host);
  const request = runner.queries.next('a');
  engine.impl = async () => thin(request, { superseded: true, resultsDelivered: false });
  await runner.load(request);
  expect(published).toHaveLength(0);
  expect(host.results).toEqual([]);
});

it('provider-cache-warm retry still fires from the thin response timings', async () => {
  vi.useFakeTimers();
  const { host } = makeHost('a');
  const runner = new SearchEngineRunner(host);
  const request = runner.queries.next('a');
  const calls: number[] = [];
  engine.impl = async (req) => { calls.push(req.sequence); return thin(req, { providerTimings: [{ providerId: 'apps', cache: 'indexing', durationMs: 1, resultCount: 0, applied: true, discardedAsStale: false }] }); };
  await runner.load(request);
  await vi.advanceTimersByTimeAsync(400);
  expect(calls.length, 'providerTimings on the thin response drive the cache-warm retry').toBeGreaterThan(1);
});

it('review: a thin response for a same-query re-run that beats its Complete progress never republishes the PREVIOUS run rows as complete for the new sequence', async () => {
  const { host, published } = makeHost('a');
  const runner = new SearchEngineRunner(host);
  const first = runner.queries.next('a');
  complete(runner, 'a', first.sequence); // previous run delivered ROWS for sequence `first`
  expect(host.resultsSequence).toBe(first.sequence);
  published.length = 0;
  const rerun = runner.queries.next('a'); // same query, new sequence
  engine.impl = async () => thin(rerun);
  await runner.load(rerun);
  expect(
    published.filter((payload) => payload.phase === 'complete' && payload.sequence === rerun.sequence),
    'rows still belong to the previous sequence: not complete for the new one'
  ).toHaveLength(0);
  // The Complete progress then finishes the run with its own rows.
  runner.applyProgress({ query: 'a', sequence: rerun.sequence, phase: 'complete', results: ROWS.slice(0, 2) as never, providerTimings: [], statusMessage: 'Showing search results', generatedAt } as never);
  const done = published.filter((payload) => payload.phase === 'complete' && payload.sequence === rerun.sequence);
  expect(done.length).toBeGreaterThan(0);
  expect(done.at(-1)!.results.map((r: { id: string }) => r.id)).toEqual(ROWS.slice(0, 2).map((r) => r.id));
});
