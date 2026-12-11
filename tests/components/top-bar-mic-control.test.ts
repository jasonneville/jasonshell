import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { beforeEach, expect, it } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';
import TopBarMicControl from '../../src/components/TopBarMicControl.svelte';

let ipc = createMockIpc();
let events = createMockEvents();
// The session state is the Rust `speech-status` feed (the latest transition); `status()` is Rust announcing one.
let feed: FakeStateFeed;
const status = async (event: Record<string, unknown>) => { feed.publish('speech-status', event); await tick(); };

beforeEach(() => {
  ipc = createMockIpc({
    capture_speech_paste_target: () => 41,
    start_speech_capture: () => ({ nonce: 7, status: 'recording' }),
    stop_speech_capture: () => ({ nonce: 7, status: 'transcribing' }),
    show_speech_history_panel: () => undefined,
  });
  events = createMockEvents();
  const tauri = tauriMocks();
  resetStateFeedsForTests();
  feed = createFakeStateFeed({ 'speech-status': { status: 'idle', nonce: null } });
  tauri.invoke.mockImplementation(feed.wrap(ipc.invoke as never, 'top-bar'));
  tauri.listen.mockImplementation(events.listen);
});

async function mount() {
  render(TopBarMicControl);
  // Followed once the first `speech-status` frame was applied (acknowledged); the retired event has no listener.
  await waitFor(() => expect(feed.ackCalls.some((ack) => ack.topic === 'speech-status')).toBe(true));
  expect(events.listenerCount('speech:status-changed')).toBe(0);
}
const mic = (name: string) => screen.getByRole('button', { name });

it('starts idle with an accessible start label and empty live status', async () => {
  await mount();
  const button = mic('Start recording and transcribe');
  expect(button.getAttribute('aria-pressed')).toBe('false');
  expect(button.getAttribute('aria-haspopup')).toBe('dialog');
  expect((button as HTMLButtonElement).disabled).toBe(false);
  expect(screen.getByRole('status').textContent).toBe('');
});

it('click starts capture with the reserved paste target and switches to the stop state', async () => {
  await mount();
  await fireEvent.click(mic('Start recording and transcribe'));
  await waitFor(() => expect(mic('Stop recording and transcribe').getAttribute('aria-pressed')).toBe('true'));
  expect(ipc.argsOf('capture_speech_paste_target')).toEqual([{ capture: false }]);
  expect(ipc.argsOf('start_speech_capture')).toEqual([{ request: { reservationId: 41 } }]);
  expect(screen.getByRole('status').textContent).toBe('Recording speech');
});

it('second click stops with the session nonce and shows a disabled transcribing state', async () => {
  await mount();
  await fireEvent.click(mic('Start recording and transcribe'));
  await fireEvent.click(await screen.findByRole('button', { name: 'Stop recording and transcribe' }));
  await waitFor(() => expect((mic('Transcribing speech') as HTMLButtonElement).disabled).toBe(true));
  expect(ipc.argsOf('stop_speech_capture')).toEqual([{ request: { nonce: 7 } }]);
});

it('status events for the active nonce drive the state, events for other sessions are ignored', async () => {
  await mount();
  await fireEvent.click(mic('Start recording and transcribe'));
  await screen.findByRole('button', { name: 'Stop recording and transcribe' });
  await status({ status: 'copied', nonce: 999 });
  expect(screen.getByRole('button', { name: 'Stop recording and transcribe' })).toBeTruthy();
  await status({ status: 'transcribing', nonce: 7, finalizationReason: 'recording_cap' });
  expect((await screen.findByRole('status')).textContent).toBe('Recording limit reached; finishing dictation.');
  await status({ status: 'copied', nonce: 7 });
  expect(await screen.findByRole('button', { name: 'Speech pasted into original target' })).toBeTruthy();
  await status({ status: 'idle', nonce: 7 });
  expect(await screen.findByRole('button', { name: 'Start recording and transcribe' })).toBeTruthy();
});

it('a failed start surfaces the normalised error code and allows a retry', async () => {
  ipc.on('start_speech_capture', () => { throw new Error('model-load-failed'); });
  await mount();
  await fireEvent.click(mic('Start recording and transcribe'));
  const failed = await screen.findByRole('button', { name: 'Speech transcription failed: model-load-failed' });
  expect(screen.getByRole('status').textContent).toBe('Speech transcription failed: model-load-failed');
  expect((failed as HTMLButtonElement).disabled).toBe(false);
});

it('unknown error text from the backend is normalised and never echoed verbatim', async () => {
  ipc.on('start_speech_capture', () => { throw new Error('C:\\secret\\path leaked'); });
  await mount();
  await fireEvent.click(mic('Start recording and transcribe'));
  await screen.findByRole('button', { name: 'Speech transcription failed: state-race' });
  expect(document.body.textContent).not.toContain('secret');
});

it('context menu and the keyboard menu keys open speech history anchored to the button', async () => {
  await mount();
  const button = mic('Start recording and transcribe');
  await fireEvent.contextMenu(button);
  await waitFor(() => expect(ipc.callsOf('show_speech_history_panel')).toHaveLength(1));
  // The panel closes (native closed event) before the next gesture; while open the gesture would toggle it closed.
  await events.emit('speech-history-panel:closed');
  await fireEvent.keyDown(button, { key: 'F10', shiftKey: true });
  await waitFor(() => expect(ipc.callsOf('show_speech_history_panel')).toHaveLength(2));
  const request = (ipc.argsOf('show_speech_history_panel')[0].request as { anchorLeft: number; anchorWidth: number });
  expect(typeof request.anchorLeft).toBe('number');
  expect(typeof request.anchorWidth).toBe('number');
});

it('a primary pointerdown pre-captures the paste target before focus moves', async () => {
  await mount();
  const button = mic('Start recording and transcribe');
  await fireEvent.pointerDown(button, { button: 0, isPrimary: true });
  expect(ipc.argsOf('capture_speech_paste_target')).toEqual([{ capture: true }]);
});

it('a speech-status feed that cannot be followed shows the failed state, never a guessed idle mic', async () => {
  const base = tauriMocks().invoke.getMockImplementation()!;
  tauriMocks().invoke.mockImplementation((command: string, args?: Record<string, unknown>) =>
    command === 'subscribe_state' ? Promise.reject({ code: 'unauthorized', message: 'Unauthorized caller' }) : base(command, args));
  render(TopBarMicControl);
  expect(await screen.findByRole('button', { name: /Speech transcription failed/ })).toBeTruthy();
});

it('a frame that repeats the applied status changes nothing', async () => {
  await mount();
  await fireEvent.click(mic('Start recording and transcribe'));
  await screen.findByRole('button', { name: 'Stop recording and transcribe' });
  await status({ status: 'recording', nonce: 7 });
  await status({ status: 'recording', nonce: 7 });
  expect(screen.getByRole('button', { name: 'Stop recording and transcribe' }).getAttribute('aria-pressed')).toBe('true');
  expect(screen.getByRole('status').textContent).toBe('Recording speech');
});
