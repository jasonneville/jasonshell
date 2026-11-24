import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, expect, it } from 'vitest';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { tauriMocks } from './setup';
import TopBarMicControl from '../../src/components/TopBarMicControl.svelte';

let ipc = createMockIpc();
let events = createMockEvents();

beforeEach(() => {
  ipc = createMockIpc({
    capture_speech_paste_target: () => 41,
    start_speech_capture: () => ({ nonce: 7, status: 'recording' }),
    stop_speech_capture: () => ({ nonce: 7, status: 'transcribing' }),
    show_speech_history_panel: () => undefined,
  });
  events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(ipc.invoke);
  tauri.listen.mockImplementation(events.listen);
});

async function mount() {
  render(TopBarMicControl);
  await waitFor(() => expect(events.listenerCount('speech:status-changed')).toBe(1));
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
  await events.emit('speech:status-changed', { status: 'copied', nonce: 999 });
  expect(screen.getByRole('button', { name: 'Stop recording and transcribe' })).toBeTruthy();
  await events.emit('speech:status-changed', { status: 'transcribing', nonce: 7, finalizationReason: 'recording_cap' });
  expect((await screen.findByRole('status')).textContent).toBe('Recording limit reached; finishing dictation.');
  await events.emit('speech:status-changed', { status: 'copied', nonce: 7 });
  expect(await screen.findByRole('button', { name: 'Speech pasted into original target' })).toBeTruthy();
  await events.emit('speech:status-changed', { status: 'idle', nonce: 7 });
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
