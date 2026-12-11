import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { tauriMocks } from './setup';
import AudioPanelSurface from '../../src/components/AudioPanelSurface.svelte';

// The panel follows the Rust `audio` feed while it is open (no pull command, no poll timer); mutation
// commands keep returning an AudioState that the panel must never use as state.
const state = (masterVolumePercent = 40) => ({
  masterVolumePercent,
  outputDevices: [{ id: 'out-1', name: 'Speakers' }, { id: 'out-2', name: 'Headset' }],
  inputDevices: [{ id: 'in-1', name: 'Built-in mic' }],
  defaultOutputDeviceId: 'out-1',
  defaultInputDeviceId: 'in-1',
  sessions: [{ id: 's1', name: 'Browser', volumePercent: 75 }, { id: 's2', name: 'Player', volumePercent: 10 }],
});
let ipc = createMockIpc();
let events = createMockEvents();
let server: FakeStateFeed;

beforeEach(() => {
  resetStateFeedsForTests();
  server = createFakeStateFeed({ audio: state() });
  ipc = createMockIpc({
    set_master_volume: ({ request }) => state((request as { volumePercent: number }).volumePercent),
    set_app_volume: () => state(),
    set_default_audio_output_device: () => state(),
    set_default_audio_input_device: () => state(),
    hide_audio_panel: () => undefined,
  }, { strict: false });
  events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, 'audio-panel'));
  tauri.listen.mockImplementation(events.listen);
});
afterEach(() => {
  vi.useRealTimers();
  resetStateFeedsForTests();
});

const master = () => screen.getByRole('slider', { name: 'Master volume' }) as HTMLInputElement;

async function open() {
  render(AudioPanelSurface);
  await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
  await events.emit('audio-panel:open');
  await screen.findByRole('slider', { name: 'Master volume' });
}

it('does not follow the feed until the panel is opened, then shows master, devices and per-app sliders', async () => {
  render(AudioPanelSurface);
  await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
  // Mount (a prewarm, before any open) may read ONE snapshot, but never keeps following.
  await waitFor(() => expect(server.subscribers('audio')).toEqual([]));
  expect(server.subscribeCalls.length).toBeLessThanOrEqual(1);
  expect(screen.getByRole('dialog', { name: 'Sound controls' })).toBeTruthy();
  await events.emit('audio-panel:open');
  expect((await screen.findByRole('slider', { name: 'Master volume' }) as HTMLInputElement).value).toBe('40');
  expect((screen.getByRole('combobox', { name: 'Output audio device' }) as HTMLSelectElement).value).toBe('out-1');
  expect((screen.getByRole('combobox', { name: 'Input audio device' }) as HTMLSelectElement).value).toBe('in-1');
  expect((screen.getByRole('slider', { name: 'Browser volume' }) as HTMLInputElement).value).toBe('75');
  expect(screen.getByRole('slider', { name: 'Player volume' })).toBeTruthy();
});

it('shows a status message instead of controls when the audio feed reports a failure', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  server.fail('audio', 'failed');
  render(AudioPanelSurface);
  await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
  await events.emit('audio-panel:open');
  expect(await screen.findByText('Audio controls unavailable')).toBeTruthy();
  expect(screen.queryByRole('slider', { name: 'Master volume' })).toBeNull();
});

it('master slider sends a normalised volume request', async () => {
  await open();
  await fireEvent.input(master(), { target: { value: '63' } });
  await waitFor(() => expect(ipc.callsOf('set_master_volume')).toHaveLength(1));
  expect(ipc.argsOf('set_master_volume')).toEqual([{ request: { volumePercent: 63 } }]);
});

it('per-application slider targets that session id', async () => {
  await open();
  await fireEvent.input(screen.getByRole('slider', { name: 'Player volume' }), { target: { value: '90' } });
  await waitFor(() => expect(ipc.callsOf('set_app_volume')).toHaveLength(1));
  expect(ipc.argsOf('set_app_volume')).toEqual([{ request: { sessionId: 's2', volumePercent: 90 } }]);
});

it('choosing default devices sends the device id for the right direction', async () => {
  await open();
  await fireEvent.change(screen.getByRole('combobox', { name: 'Output audio device' }), { target: { value: 'out-2' } });
  await waitFor(() => expect(ipc.callsOf('set_default_audio_output_device')).toHaveLength(1));
  expect(ipc.argsOf('set_default_audio_output_device')).toEqual([{ request: { deviceId: 'out-2' } }]);
  expect(ipc.callsOf('set_default_audio_input_device')).toHaveLength(0);
});

it('changes pushed by Rust reach the open panel', async () => {
  await open();
  server.publish('audio', state(55));
  await waitFor(() => expect(master().value).toBe('55'));
});

it('a command result is never state: the slider follows the feed, not the mutation return value', async () => {
  await open();
  let settle!: () => void;
  const gate = new Promise<void>((resolve) => { settle = resolve; });
  // Rust committed 62 (it clamped the request) and replies with an unrelated AudioState the panel must never use.
  ipc.on('set_master_volume', async () => { await gate; server.project('audio', () => state(62)); return state(99); });
  await fireEvent.input(master(), { target: { value: '63' } });
  await waitFor(() => expect(ipc.callsOf('set_master_volume')).toHaveLength(1));
  expect(master().value).toBe('63');
  settle();
  await waitFor(() => expect(master().value).toBe('62'));
  await new Promise((resolve) => setTimeout(resolve, 20));
  expect(master().value).toBe('62');
  server.project('audio', () => state(61));
  server.publish('audio', state(61));
  await waitFor(() => expect(master().value).toBe('61'));
});

it('keeps the optimistic slider value while a command is in flight and applies the newest feed snapshot after it settles', async () => {
  await open();
  let settle!: () => void;
  const gate = new Promise<void>((resolve) => { settle = resolve; });
  ipc.on('set_master_volume', async () => { await gate; return state(63); });
  await fireEvent.input(master(), { target: { value: '63' } });
  await waitFor(() => expect(ipc.callsOf('set_master_volume')).toHaveLength(1));
  server.publish('audio', state(41)); // a poll frame produced before the command committed
  await waitFor(() => expect(server.ackCalls.length).toBeGreaterThanOrEqual(2));
  expect(master().value).toBe('63');
  server.publish('audio', state(63)); // the post-commit frame
  settle();
  await waitFor(() => expect(master().value).toBe('63'));
  expect(ipc.callsOf('set_master_volume')).toHaveLength(1);
});

it('a failed update reports the error; the next feed snapshot restores the controls with Rust\'s real value', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  await open();
  ipc.on('set_master_volume', () => { throw new Error('denied'); });
  await fireEvent.input(master(), { target: { value: '10' } });
  expect(await screen.findByText('Audio update failed')).toBeTruthy();
  expect(ipc.calls.filter((call) => call.command.startsWith('get_'))).toHaveLength(0); // no pull to re-read
  server.publish('audio', state(40));
  await waitFor(() => expect(screen.queryByText('Audio update failed')).toBeNull());
  expect(master().value).toBe('40');
});

it('refresh subscribes again; Escape and the close button hide the panel and release the feed', async () => {
  await open();
  const before = server.subscribeCalls.length;
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh sound devices' }));
  await waitFor(() => expect(server.subscribeCalls).toHaveLength(before + 1));
  expect(server.subscribeCalls[before].owner).toBeGreaterThan(server.subscribeCalls[before - 1].owner);
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(ipc.callsOf('hide_audio_panel')).toHaveLength(1));
  await waitFor(() => expect(server.subscribers('audio')).toEqual([]));
  await fireEvent.click(screen.getByRole('button', { name: 'Close sound controls' }));
  await waitFor(() => expect(ipc.callsOf('hide_audio_panel')).toHaveLength(2));
});

it('never polls: a minute of fake time adds no IPC except feed acknowledgements', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await open();
  const before = ipc.calls.length;
  await vi.advanceTimersByTimeAsync(60_000);
  expect(ipc.calls.length).toBe(before);
  await events.emit('audio-panel:closed');
  await waitFor(() => expect(server.subscribers('audio')).toEqual([]));
});

it('an older command that fails after a newer one was issued is ignored: no error, the slider stays on the newest value', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  await open();
  let failFirst!: () => void;
  const firstFails = new Promise<void>((_, reject) => { failFirst = () => reject(new Error('denied')); });
  let call = 0;
  ipc.on('set_master_volume', async () => { call += 1; if (call === 1) await firstFails; return state(70); });
  server.project('audio', () => state(70)); // what Rust holds once the newer command committed
  await fireEvent.input(master(), { target: { value: '60' } });
  await fireEvent.input(master(), { target: { value: '70' } });
  await waitFor(() => expect(ipc.callsOf('set_master_volume').length).toBeGreaterThanOrEqual(1));
  failFirst();
  await new Promise((resolve) => setTimeout(resolve, 30));
  expect(screen.queryByText('Audio update failed')).toBeNull();
  expect(master().value).toBe('70');
});

it('the dead cross-window refresh event contract stays gone', async () => {
  const { IPC_EVENTS } = await import('../../src/ipc/events');
  expect(Object.values(IPC_EVENTS) as string[]).not.toContain('audio:refresh');
});

it('a frame that arrives before the command resolves is held; the first frame of the refresh after it wins', async () => {
  await open();
  let settle!: () => void;
  const gate = new Promise<void>((resolve) => { settle = resolve; });
  ipc.on('set_master_volume', async () => { await gate; return state(99); });
  await fireEvent.input(master(), { target: { value: '63' } });
  await waitFor(() => expect(ipc.callsOf('set_master_volume')).toHaveLength(1));
  server.project('audio', () => state(64));
  server.publish('audio', state(64)); // post-commit frame, still before the reply
  await waitFor(() => expect(server.ackCalls.length).toBeGreaterThanOrEqual(2));
  expect(master().value).toBe('63');
  settle();
  await waitFor(() => expect(master().value).toBe('64'));
});

it('frames held back while a command is pending are dropped; once it settles the panel shows what Rust holds then', async () => {
  await open();
  const subscribesAtStart = server.subscribeCalls.length;
  let settle!: () => void;
  const gate = new Promise<void>((resolve) => { settle = resolve; });
  ipc.on('set_master_volume', async () => { await gate; return state(63); });
  await fireEvent.input(master(), { target: { value: '63' } });
  await waitFor(() => expect(ipc.callsOf('set_master_volume')).toHaveLength(1));
  server.publish('audio', state(41)); // produced before the command committed: never applied
  await waitFor(() => expect(server.ackCalls.length).toBeGreaterThanOrEqual(2));
  expect(master().value).toBe('63');
  // Rust settled on a value the optimistic slider could not know (it clamped the request); no further frame follows.
  server.project('audio', () => state(70));
  settle();
  await waitFor(() => expect(master().value).toBe('70'));
  // The authoritative value came from a fresh subscription (the first frame is read after the mutation).
  expect(server.subscribeCalls).toHaveLength(subscribesAtStart + 1);
  expect(server.subscribeCalls[subscribesAtStart].owner).toBeGreaterThan(server.subscribeCalls[subscribesAtStart - 1].owner);
});

// Menu-open latency (fix #2, D4): stale-while-revalidate. Mount (which now happens at prewarm, before any open) reads
// one snapshot so the first open already has data; a reopen shows the previous state at once while the follow refreshes.
const loadingText = () => screen.queryByText('Loading audio controls…');

it('mount reads one snapshot without following, so the first open already has data', async () => {
  render(AudioPanelSurface);
  await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
  await waitFor(() => expect(server.subscribeCalls).toHaveLength(1));
  await waitFor(() => expect(server.subscribers('audio')).toEqual([]));
  server.hold('audio'); // the follow started by the open has not delivered a frame yet
  await events.emit('audio-panel:open');
  await waitFor(() => expect(server.subscribeCalls).toHaveLength(2));
  expect(loadingText()).toBeNull();
  expect(master().value).toBe('40');
  expect((screen.getByRole('combobox', { name: 'Output audio device' }) as HTMLSelectElement).value).toBe('out-1');
});

it('a reopen after close shows the previous state immediately, without the loading skeleton, then refreshes', async () => {
  await open();
  await events.emit('audio-panel:closed');
  await waitFor(() => expect(server.subscribers('audio')).toEqual([]));
  server.project('audio', () => state(55));
  server.hold('audio');
  await events.emit('audio-panel:open');
  await waitFor(() => expect(server.subscribers('audio')).toHaveLength(1));
  expect(loadingText()).toBeNull();
  expect(master().value).toBe('40'); // the stale state, not a skeleton
  server.release('audio');
  await waitFor(() => expect(master().value).toBe('55'));
});

it('the skeleton shows only while no state was ever received, and gives way to the first frame', async () => {
  server.hold('audio'); // the mount snapshot never arrives
  render(AudioPanelSurface);
  await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
  await events.emit('audio-panel:open');
  expect(await screen.findByText('Loading audio controls…')).toBeTruthy();
  expect(screen.queryByRole('slider', { name: 'Master volume' })).toBeNull();
  server.release('audio');
  expect((await screen.findByRole('slider', { name: 'Master volume' }) as HTMLInputElement).value).toBe('40');
  expect(loadingText()).toBeNull();
});

it('errors are unchanged: a failing mount read leaves no unhandled rejection, the open reports it, Refresh recovers', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  server.fail('audio', 'failed');
  render(AudioPanelSurface);
  await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
  await events.emit('audio-panel:open');
  expect(await screen.findByText('Audio controls unavailable')).toBeTruthy();
  server.clearFailures();
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh sound devices' }));
  expect((await screen.findByRole('slider', { name: 'Master volume' }) as HTMLInputElement).value).toBe('40');
});

it('a stale state is not hidden behind an error banner once a later frame fails: the old controls stay', async () => {
  await open();
  await events.emit('audio-panel:closed');
  await waitFor(() => expect(server.subscribers('audio')).toEqual([]));
  server.fail('audio', 'failed');
  await events.emit('audio-panel:open');
  await new Promise((resolve) => setTimeout(resolve, 30));
  // Pins today's behaviour: with a state held, a feed failure does not replace the controls.
  expect(screen.queryByText('Audio controls unavailable')).toBeNull();
  expect(master().value).toBe('40');
});
