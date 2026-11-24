import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { tauriMocks } from './setup';
import AudioPanelSurface from '../../src/components/AudioPanelSurface.svelte';

const state = () => ({
  masterVolumePercent: 40,
  outputDevices: [{ id: 'out-1', name: 'Speakers' }, { id: 'out-2', name: 'Headset' }],
  inputDevices: [{ id: 'in-1', name: 'Built-in mic' }],
  defaultOutputDeviceId: 'out-1',
  defaultInputDeviceId: 'in-1',
  sessions: [{ id: 's1', name: 'Browser', volumePercent: 75 }, { id: 's2', name: 'Player', volumePercent: 10 }],
});
let ipc = createMockIpc();
let events = createMockEvents();

beforeEach(() => {
  ipc = createMockIpc({
    get_audio_state: state,
    set_master_volume: ({ request }) => ({ ...state(), masterVolumePercent: (request as { volumePercent: number }).volumePercent }),
    set_app_volume: () => state(),
    set_default_audio_output_device: () => state(),
    set_default_audio_input_device: () => state(),
    hide_audio_panel: () => undefined,
  });
  events = createMockEvents();
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(ipc.invoke);
  tauri.listen.mockImplementation(events.listen);
});
afterEach(() => vi.useRealTimers());

async function open() {
  render(AudioPanelSurface);
  await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
  await events.emit('audio-panel:open');
  await screen.findByRole('slider', { name: 'Master volume' });
}

it('does not read audio state until the panel is opened, then shows master, devices and per-app sliders', async () => {
  render(AudioPanelSurface);
  await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
  expect(ipc.callsOf('get_audio_state')).toHaveLength(0);
  expect(screen.getByRole('dialog', { name: 'Sound controls' })).toBeTruthy();
  await events.emit('audio-panel:open');
  expect((await screen.findByRole('slider', { name: 'Master volume' }) as HTMLInputElement).value).toBe('40');
  expect((screen.getByRole('combobox', { name: 'Output audio device' }) as HTMLSelectElement).value).toBe('out-1');
  expect((screen.getByRole('combobox', { name: 'Input audio device' }) as HTMLSelectElement).value).toBe('in-1');
  expect((screen.getByRole('slider', { name: 'Browser volume' }) as HTMLInputElement).value).toBe('75');
  expect(screen.getByRole('slider', { name: 'Player volume' })).toBeTruthy();
});

it('shows a status message instead of controls when the audio state cannot be read', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  ipc.on('get_audio_state', () => { throw new Error('mmdevice'); });
  render(AudioPanelSurface);
  await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
  await events.emit('audio-panel:open');
  expect(await screen.findByText('Audio controls unavailable')).toBeTruthy();
  expect(screen.queryByRole('slider', { name: 'Master volume' })).toBeNull();
});

it('master slider sends a normalised volume request', async () => {
  await open();
  await fireEvent.input(screen.getByRole('slider', { name: 'Master volume' }), { target: { value: '63' } });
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

it('a failed update reports the error and re-reads the authoritative state', async () => {
  vi.spyOn(console, 'error').mockImplementation(() => {});
  await open();
  ipc.on('set_master_volume', () => { throw new Error('denied'); });
  const before = ipc.callsOf('get_audio_state').length;
  await fireEvent.input(screen.getByRole('slider', { name: 'Master volume' }), { target: { value: '10' } });
  expect(await screen.findByText('Audio update failed')).toBeTruthy();
  await waitFor(() => expect(ipc.callsOf('get_audio_state').length).toBeGreaterThan(before));
});

it('refresh button re-reads state; Escape and the close button hide the panel', async () => {
  await open();
  await fireEvent.click(screen.getByRole('button', { name: 'Refresh sound devices' }));
  await waitFor(() => expect(ipc.callsOf('get_audio_state')).toHaveLength(2));
  await fireEvent.keyDown(window, { key: 'Escape' });
  await waitFor(() => expect(ipc.callsOf('hide_audio_panel')).toHaveLength(1));
  await fireEvent.click(screen.getByRole('button', { name: 'Close sound controls' }));
  await waitFor(() => expect(ipc.callsOf('hide_audio_panel')).toHaveLength(2));
});

it('polls while visible and stops polling once the panel closes', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  await open();
  const base = ipc.callsOf('get_audio_state').length;
  await vi.advanceTimersByTimeAsync(2100);
  expect(ipc.callsOf('get_audio_state').length).toBeGreaterThan(base);
  const polled = ipc.callsOf('get_audio_state').length;
  await events.emit('audio-panel:closed');
  await vi.advanceTimersByTimeAsync(10_000);
  expect(ipc.callsOf('get_audio_state').length).toBe(polled);
});
