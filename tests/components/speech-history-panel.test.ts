import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { tauriMocks } from './setup';
import SpeechHistoryPanelSurface from '../../src/components/SpeechHistoryPanelSurface.svelte';

const entries = Array.from({ length: 7 }, (_, index) => ({ nonce: index + 1, transcript: `Transcript number ${index + 1}`, outcome: index === 0 ? 'copied' : 'clipboardUnavailable' }));
let ipc = createMockIpc();
let events = createMockEvents();
// Rust owns the list: the `speech-history` feed delivers it as the first frame of a subscription (no pull command).
let server: FakeStateFeed;

beforeEach(() => {
  resetStateFeedsForTests();
  ipc = createMockIpc({
    copy_speech_history_transcript: () => undefined,
    hide_speech_history_panel: () => undefined,
  });
  server = createFakeStateFeed({ 'speech-history': entries });
  events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, 'speech-history-panel'));
  tauri.listen.mockImplementation(events.listen);
});
afterEach(() => resetStateFeedsForTests());

async function openPanel() {
  render(SpeechHistoryPanelSurface);
  await waitFor(() => expect(events.listenerCount('speech-history-panel:open')).toBe(1));
  await events.emit('speech-history-panel:open');
  await screen.findByRole('list', { name: 'Recent speech transcriptions' });
}

it('loads history only when opened and shows the five most recent entries with their outcome', async () => {
  render(SpeechHistoryPanelSurface);
  await waitFor(() => expect(events.listenerCount('speech-history-panel:open')).toBe(1));
  expect(server.subscribeCalls.filter((call) => call.topic === 'speech-history')).toHaveLength(0);
  expect(screen.getByRole('dialog', { name: 'Speech history' })).toBeTruthy();
  await events.emit('speech-history-panel:open');
  const list = await screen.findByRole('list', { name: 'Recent speech transcriptions' });
  const rows = within(list).getAllByRole('listitem');
  expect(rows).toHaveLength(5);
  expect(rows[0].textContent).toContain('Transcript number 1');
  expect(rows[0].textContent).toContain('Copied to clipboard');
  expect(rows[1].textContent).toContain('Not copied');
  expect(server.subscribeCalls.filter((call) => call.topic === 'speech-history')).toHaveLength(1);
});

it('shows an empty state when there is no history', async () => {
  server.publish('speech-history', []);
  render(SpeechHistoryPanelSurface);
  await waitFor(() => expect(events.listenerCount('speech-history-panel:open')).toBe(1));
  await events.emit('speech-history-panel:open');
  expect(await screen.findByText('No speech transcriptions this session.')).toBeTruthy();
});

it('shows an unavailable state when loading fails', async () => {
  server.fail('speech-history', 'unavailable');
  render(SpeechHistoryPanelSurface);
  await waitFor(() => expect(events.listenerCount('speech-history-panel:open')).toBe(1));
  await events.emit('speech-history-panel:open');
  expect(await screen.findByText('Speech history is unavailable.')).toBeTruthy();
});

it('copying sends the entry nonce and marks the row copied', async () => {
  await openPanel();
  const rows = screen.getAllByRole('listitem');
  await fireEvent.click(within(rows[1]).getByRole('button', { name: 'Copy speech transcription' }));
  await waitFor(() => expect(within(screen.getAllByRole('listitem')[1]).getByText('Copied to clipboard')).toBeTruthy());
  expect(ipc.argsOf('copy_speech_history_transcript')).toEqual([{ request: { nonce: 2 } }]);
});

it('a failed copy reports the error and keeps the row retryable', async () => {
  ipc.on('copy_speech_history_transcript', () => { throw new Error('clipboard busy'); });
  await openPanel();
  const row = screen.getAllByRole('listitem')[2];
  await fireEvent.click(within(row).getByRole('button', { name: 'Copy speech transcription' }));
  expect(await within(row).findByText('Copy failed. Try again.')).toBeTruthy();
  expect((within(row).getByRole('button', { name: 'Copy speech transcription' }) as HTMLButtonElement).disabled).toBe(false);
});

it('Escape and the close button hide the panel; the closed event clears the rows', async () => {
  await openPanel();
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(ipc.callsOf('hide_speech_history_panel')).toHaveLength(1));
  await fireEvent.click(screen.getByRole('button', { name: 'Close speech history' }));
  await waitFor(() => expect(ipc.callsOf('hide_speech_history_panel')).toHaveLength(2));
  await events.emit('speech-history-panel:closed');
  await waitFor(() => expect(screen.queryByRole('list', { name: 'Recent speech transcriptions' })).toBeNull());
  // Closing releases the feed: Rust produces no transcript for a closed panel.
  await waitFor(() => expect(server.subscribers('speech-history')).toEqual([]));
});

it('losing window focus hides the panel', async () => {
  await openPanel();
  await fireEvent.blur(window);
  await waitFor(() => expect(ipc.callsOf('hide_speech_history_panel')).toHaveLength(1));
});

it('a copy that settles after the panel reopened changes nothing in the reloaded list', async () => {
  let finish!: () => void;
  ipc.on('copy_speech_history_transcript', () => new Promise<undefined>((resolve) => { finish = () => resolve(undefined); }));
  await openPanel();
  const second = screen.getAllByRole('listitem')[1];
  await fireEvent.click(within(second).getByRole('button'));
  await waitFor(() => expect(finish).toBeTypeOf('function'));
  await events.emit('speech-history-panel:open');
  await waitFor(() => expect(server.subscribeCalls.filter((call) => call.topic === 'speech-history')).toHaveLength(2));
  finish();
  await new Promise((resolve) => setTimeout(resolve, 0));
  const rows = screen.getAllByRole('listitem');
  expect(rows[1].textContent).toContain('Not copied');
  expect(within(rows[1]).getByRole<HTMLButtonElement>('button').disabled).toBe(false);
});

it('a failed copy reports on its own row only', async () => {
  ipc.on('copy_speech_history_transcript', () => { throw new Error('clipboard busy'); });
  await openPanel();
  const rows = screen.getAllByRole('listitem');
  const before = rows.map((row) => row.textContent);
  await fireEvent.click(within(rows[2]).getByRole('button'));
  await waitFor(() => expect(screen.getAllByRole('listitem')[2].textContent).not.toBe(before[2]));
  const after = screen.getAllByRole('listitem').map((row) => row.textContent);
  expect(after.filter((text, index) => index !== 2 && text !== before[index])).toEqual([]);
});
