import { fireEvent, render } from '@testing-library/svelte';
import { expect, it } from 'vitest';
import CommandRunTranscript from '../../src/features/command-panel/CommandRunTranscript.svelte';
import { TRANSCRIPT_INITIAL_ROWS, transcriptWindow } from '../../src/features/command-panel/transcript';
import type { QuickCommandRunHistoryEntry } from '../../src/lib/quickCommands';

// Real mounted transcript component; the history controller is a minimal stand-in for its view helpers only.
type Line = QuickCommandRunHistoryEntry['transcript'][number];
const noop = () => {};
const history = {
  transcriptSegments: (_run: string, _seq: unknown, _key: string, body: string) => (body ? [{ text: body, kind: null }] : []),
  handleTranscriptFontZoomWheel: noop, handleTranscriptKeydown: noop, handleTranscriptContextMenu: noop,
  handleTranscriptUrlClick: noop, handleTranscriptUrlAuxClick: noop, handleTranscriptUrlContextMenu: noop
} as never;
const row = (sequence: number, kind = 'stdout', body = `row-${sequence}`): Line => ({
  sequence, kind, body, atEpochMs: sequence, requestId: null, prompt: null, secret: false, redacted: false, pending: false
} as Line);
function runOf(transcript: Line[], runId = 'r1'): QuickCommandRunHistoryEntry {
  return { runId, commandId: 'c', processId: 1, startedAtEpochMs: 1, finishedAtEpochMs: null, running: true, exitCode: null,
    stdout: '', stderr: '', stdoutTruncated: false, stderrTruncated: false, transcript } as unknown as QuickCommandRunHistoryEntry;
}
const lines = (view: { container: HTMLElement }) => Array.from(view.container.querySelectorAll('.command-transcript-line'));

it('renders only the newest rows of a full 256-row run and offers the earlier rows', async () => {
  const view = render(CommandRunTranscript, { run: runOf(Array.from({ length: 256 }, (_, i) => row(i))), history });
  expect(lines(view)).toHaveLength(TRANSCRIPT_INITIAL_ROWS);
  expect(lines(view).at(-1)?.textContent).toBe('row-255');
  expect(lines(view)[0].textContent).toBe(`row-${256 - TRANSCRIPT_INITIAL_ROWS}`);
  const more = view.getByRole('button', { name: /show earlier/i });
  expect(more.textContent).toContain(String(256 - TRANSCRIPT_INITIAL_ROWS));
  await fireEvent.click(more);
  expect(lines(view).length).toBeGreaterThan(TRANSCRIPT_INITIAL_ROWS);
  expect(lines(view).at(-1)?.textContent).toBe('row-255');
});

it('reveals every row after enough clicks and then drops the control', async () => {
  const view = render(CommandRunTranscript, { run: runOf(Array.from({ length: 256 }, (_, i) => row(i))), history });
  while (view.queryByRole('button', { name: /show earlier/i })) await fireEvent.click(view.getByRole('button', { name: /show earlier/i }));
  expect(lines(view)).toHaveLength(256);
  expect(lines(view)[0].textContent).toBe('row-0');
});

it('renders short transcripts without a control and keeps the region semantics', () => {
  const view = render(CommandRunTranscript, { run: runOf([row(0), row(1, 'system', 'output truncated')]), history });
  expect(lines(view)).toHaveLength(2);
  expect(view.queryByRole('button', { name: /show earlier/i })).toBeNull();
  expect(view.getByRole('region', { name: 'Merged transcript' })).toBeTruthy();
});

it('keeps the newest row visible as rows stream in past the window', async () => {
  const rows = Array.from({ length: TRANSCRIPT_INITIAL_ROWS }, (_, i) => row(i));
  const view = render(CommandRunTranscript, { run: runOf(rows), history });
  await view.rerender({ run: runOf([...rows, row(TRANSCRIPT_INITIAL_ROWS)]), history });
  expect(lines(view)).toHaveLength(TRANSCRIPT_INITIAL_ROWS);
  expect(lines(view).at(-1)?.textContent).toBe(`row-${TRANSCRIPT_INITIAL_ROWS}`);
});

it('pins a leading system truncation marker above the hidden rows', () => {
  const all = [row(0, 'system', 'earlier output dropped'), ...Array.from({ length: 255 }, (_, i) => row(i + 1))];
  const view = render(CommandRunTranscript, { run: runOf(all), history });
  expect(lines(view)[0].textContent).toBe('earlier output dropped');
  expect(lines(view)).toHaveLength(TRANSCRIPT_INITIAL_ROWS + 1);
});

it('does not carry "Show earlier" expansion to a different run in a reused instance', async () => {
  const all = Array.from({ length: 256 }, (_, i) => row(i));
  const view = render(CommandRunTranscript, { run: runOf(all, 'r1'), history });
  await fireEvent.click(view.getByRole('button', { name: /show earlier/i }));
  expect(lines(view)).toHaveLength(TRANSCRIPT_INITIAL_ROWS * 2);
  await view.rerender({ run: runOf(all, 'r2'), history });
  expect(lines(view)).toHaveLength(TRANSCRIPT_INITIAL_ROWS);
});

it('transcriptWindow slices the tail and counts hidden rows', () => {
  const all = Array.from({ length: 10 }, (_, i) => row(i));
  expect(transcriptWindow(all, 4)).toMatchObject({ hidden: 6, pinned: null });
  expect(transcriptWindow(all, 4).rows.map((r) => r.sequence)).toEqual([6, 7, 8, 9]);
  expect(transcriptWindow(all, 40)).toMatchObject({ hidden: 0 });
});
