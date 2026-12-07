// Webview-reload safety: Rust's latest search sequence only moves up, so a restarted counter would be answered "superseded".
// The top bar's SearchEngineRunner must seed its sequence counter from a monotonic clock epoch (Date.now()), not 0.
// (A component test because the compiled dist-tests module has extensionless imports and cannot load under plain node.)
import { afterEach, expect, it, vi } from 'vitest';
import { SearchEngineRunner } from '../../src/features/top-bar/topBarSearchEngine';

const runner = () => new SearchEngineRunner({} as never);
afterEach(() => { vi.useRealTimers(); });

it('a fresh runner does not restart at 0: its first sequence is far above any small prior counter', () => {
  expect(runner().queries.next('a').sequence).toBeGreaterThan(1_000_000);
});

it('a runner created later starts above everything an earlier page instance issued, even after a long typing burst', () => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(1_800_000_000_000);
  const previous = runner();
  let last = 0;
  for (let i = 0; i < 500; i += 1) last = previous.queries.next(`q${i}`).sequence;
  vi.setSystemTime(1_800_000_000_000 + 5_000);
  expect(runner().queries.next('a').sequence).toBeGreaterThan(last);
});

it('sequences within one runner stay strictly increasing', () => {
  const { queries } = runner();
  const seq = ['a', 'b', 'c'].map((q) => queries.next(q).sequence);
  expect(seq[0]).toBeLessThan(seq[1]);
  expect(seq[1]).toBeLessThan(seq[2]);
  expect(queries.currentSequence()).toBe(seq[2]);
});
