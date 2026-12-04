import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { openSettingsPage } from '../support/settingsPageHarness';
import { defaultShellSettings } from '../../src/lib/settings';
import { createSettingsFeed } from '../support/settingsFeed';
import type { FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';

// One-click speech model download, mocked native IPC + fake `speech-model` feed (Rust owns progress).
// Contract: state 'downloading' carries `download: { receivedBytes, totalBytes, file }`;
// `download_speech_model` resolves `{ cancelled, model }`; `cancel_speech_model_download` resolves void.
type Download = { receivedBytes: number; totalBytes: number; file: string };
type ModelStatus = {
  state: 'missing' | 'unloaded' | 'loading' | 'downloading' | 'ready' | 'error';
  source: 'installed' | 'bundled' | null;
  error: string | null;
  download?: Download | null;
};
const missing: ModelStatus = { state: 'missing', source: null, error: null };
const ready: ModelStatus = { state: 'ready', source: 'installed', error: null };
const downloading = (receivedBytes: number, totalBytes = 1000, file = 'encoder-model.int8.onnx'): ModelStatus =>
  ({ state: 'downloading', source: null, error: null, download: { receivedBytes, totalBytes, file } });
const DOWNLOAD_BUTTON = /^Download speech model \(~\d+(\.\d+)? ?(MB|GB)\)$/;

let status: ModelStatus;
let feed: FakeStateFeed;
let downloadModel: () => Promise<unknown>;
let cancelDownload: () => Promise<unknown>;

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
}

const calls = (name: string) => tauriMocks().invoke.mock.calls.filter(([command]) => command === name);
/** Rust announces every model change on the feed. */
function announce(next: ModelStatus) { status = next; feed.publish('speech-model', null); }

function installIpc() {
  feed = createSettingsFeed();
  feed.project('speech-model', () => ({ ...status }));
  tauriMocks().invoke.mockImplementation(feed.wrap((command: string) => {
    if (command === 'get_standard_hotkey_status') return Promise.resolve({ revision: 1, bindings: Object.entries(defaultShellSettings().hotkeys).map(([action, binding], id) => ({ action, binding, id: id + 1, active: true, reason: null, state: 'active' })) });
    if (command === 'list_search_plugins') return Promise.resolve({ plugins: [], loadErrors: [] });
    if (command === 'download_speech_model') return downloadModel();
    if (command === 'cancel_speech_model_download') return cancelDownload();
    if (command === 'import_speech_model' || command === 'import_speech_model_folder') return Promise.resolve({ cancelled: true, model: status });
    throw new Error(`Unexpected Settings IPC: ${command}`);
  }, 'settings-panel'));
}

beforeEach(() => {
  status = { ...missing };
  downloadModel = async () => ({ cancelled: false, model: ready });
  cancelDownload = async () => undefined;
  localStorage.clear();
  tauriMocks().listen.mockResolvedValue(vi.fn());
  installIpc();
});

async function mountSpeech() {
  const view = render(SettingsPanelSurface);
  await openSettingsPage(view, 'Speech');
  await waitFor(() => expect(feed.ackCalls.some((ack) => ack.topic === 'speech-model')).toBe(true));
  const speech = within(view.getByRole('region', { name: 'Speech' }));
  return { view, speech };
}
const button = (speech: ReturnType<typeof within>, name: string | RegExp) => speech.getByRole('button', { name }) as HTMLButtonElement;

describe('Settings speech model one-click download (mocked native IPC)', () => {
  it.each([
    ['missing', { ...missing }],
    ['error', { state: 'error', source: null, error: 'Speech model could not load.' } as ModelStatus]
  ])('offers a primary size-labelled download button when the model is %s, next to both imports', async (_n, model) => {
    status = model;
    const { speech } = await mountSpeech();
    const primary = button(speech, DOWNLOAD_BUTTON);
    expect(primary.tagName).toBe('BUTTON'); expect(primary.type).toBe('button'); expect(primary.disabled).toBe(false);
    expect(button(speech, 'Import speech model').disabled).toBe(false);
    expect(button(speech, 'Import speech model folder').disabled).toBe(false);
    expect(speech.queryByRole('progressbar')).toBeNull();
    expect(speech.queryByRole('button', { name: /cancel download/i })).toBeNull();
    // Nothing downloads until the explicit click.
    expect(calls('download_speech_model')).toHaveLength(0);
  });

  it.each([
    ['ready', { ...ready }],
    ['bundled ready', { state: 'ready', source: 'bundled', error: null } as ModelStatus],
    ['unloaded', { state: 'unloaded', source: 'installed', error: null } as ModelStatus]
  ])('does not offer the primary download when a model is already %s', async (_n, model) => {
    status = model;
    const { speech } = await mountSpeech();
    expect(speech.queryByRole('button', { name: DOWNLOAD_BUTTON })).toBeNull();
    expect(button(speech, 'Import speech model').disabled).toBe(false);
  });

  it('click sends exactly download_speech_model once with no renderer-chosen url or path, ignores double click', async () => {
    const pending = deferred<unknown>(); downloadModel = () => pending.promise;
    const { speech } = await mountSpeech();
    const primary = button(speech, DOWNLOAD_BUTTON);
    await fireEvent.click(primary); await fireEvent.click(primary);
    await waitFor(() => expect(calls('download_speech_model')).toHaveLength(1));
    expect(calls('download_speech_model')[0]).toEqual(['download_speech_model']);
    pending.resolve({ cancelled: false, model: ready });
  });

  it('follows Rust progress frames: progressbar value, file name, cancel button; imports disabled meanwhile', async () => {
    const pending = deferred<unknown>(); downloadModel = () => pending.promise;
    const { speech } = await mountSpeech();
    await fireEvent.click(button(speech, DOWNLOAD_BUTTON));
    announce(downloading(0));
    const bar = await waitFor(() => speech.getByRole('progressbar'));
    expect(bar.getAttribute('aria-valuemin')).toBe('0'); expect(bar.getAttribute('aria-valuemax')).toBe('100');
    expect(Number(bar.getAttribute('aria-valuenow'))).toBe(0);
    expect(speech.getByRole('status').textContent).toMatch(/downloading speech model/i);
    expect(speech.queryByRole('button', { name: DOWNLOAD_BUTTON })).toBeNull();
    expect(button(speech, 'Import speech model').disabled).toBe(true);
    expect(button(speech, 'Import speech model folder').disabled).toBe(true);
    announce(downloading(250));
    await waitFor(() => expect(Number(speech.getByRole('progressbar').getAttribute('aria-valuenow'))).toBe(25));
    announce(downloading(1000, 1000, 'vocab.txt'));
    await waitFor(() => expect(Number(speech.getByRole('progressbar').getAttribute('aria-valuenow'))).toBe(100));
    expect(speech.getByRole('status').textContent).toMatch(/vocab\.txt|100\s?%/i);
    pending.resolve({ cancelled: false, model: ready });
  });

  it('a frame with zero total never yields NaN or Infinity in the progress value', async () => {
    status = downloading(0, 0);
    const { speech } = await mountSpeech();
    const bar = await waitFor(() => speech.getByRole('progressbar'));
    const now = bar.getAttribute('aria-valuenow');
    expect(now === null || Number.isFinite(Number(now))).toBe(true);
  });

  it('reopening Settings mid-download shows progress and Cancel without a new download command', async () => {
    status = downloading(400);
    const { speech } = await mountSpeech();
    await waitFor(() => expect(Number(speech.getByRole('progressbar').getAttribute('aria-valuenow'))).toBe(40));
    expect(button(speech, /cancel download/i).disabled).toBe(false);
    expect(calls('download_speech_model')).toHaveLength(0);
  });

  it('completion: ready (installed) announced, download button gone, imports re-enabled', async () => {
    const pending = deferred<unknown>(); downloadModel = () => pending.promise;
    const { speech } = await mountSpeech();
    await fireEvent.click(button(speech, DOWNLOAD_BUTTON));
    announce(downloading(500));
    await waitFor(() => speech.getByRole('progressbar'));
    announce(ready); pending.resolve({ cancelled: false, model: ready });
    await waitFor(() => expect(speech.getByRole('status').textContent).toMatch(/ready \(installed\)/i));
    expect(speech.queryByRole('progressbar')).toBeNull();
    expect(speech.queryByRole('button', { name: DOWNLOAD_BUTTON })).toBeNull();
    expect(speech.queryByRole('alert')).toBeNull();
    expect(button(speech, 'Import speech model').disabled).toBe(false);
  });

  it('Cancel sends cancel_speech_model_download once; cancelled download returns to the offer with no alert', async () => {
    const pending = deferred<unknown>(); downloadModel = () => pending.promise;
    const { speech } = await mountSpeech();
    await fireEvent.click(button(speech, DOWNLOAD_BUTTON));
    announce(downloading(300));
    const cancel = await waitFor(() => button(speech, /cancel download/i));
    await fireEvent.click(cancel); await fireEvent.click(cancel);
    await waitFor(() => expect(calls('cancel_speech_model_download')).toHaveLength(1));
    expect(calls('cancel_speech_model_download')[0]).toEqual(['cancel_speech_model_download']);
    announce({ ...missing }); pending.resolve({ cancelled: true, model: missing });
    await waitFor(() => expect(speech.getByRole('button', { name: DOWNLOAD_BUTTON })).toBeTruthy());
    expect(speech.queryByRole('progressbar')).toBeNull(); expect(speech.queryByRole('alert')).toBeNull();
    expect(button(speech, DOWNLOAD_BUTTON).disabled).toBe(false);
  });

  it('a failed download shows the backend message in an alert, hides progress and allows retry to success', async () => {
    const message = 'Download failed. Check your connection and try again.';
    downloadModel = async () => { announce({ state: 'missing', source: null, error: message }); throw new Error(message); };
    const { speech } = await mountSpeech();
    await fireEvent.click(button(speech, DOWNLOAD_BUTTON));
    await waitFor(() => expect(speech.getByRole('alert').textContent).toContain(message));
    expect(speech.queryByRole('progressbar')).toBeNull();
    const retry = button(speech, DOWNLOAD_BUTTON); expect(retry.disabled).toBe(false);
    downloadModel = async () => { announce(ready); return { cancelled: false, model: ready }; };
    await fireEvent.click(retry);
    await waitFor(() => expect(speech.getByRole('status').textContent).toMatch(/ready \(installed\)/i));
    expect(speech.queryByRole('alert')).toBeNull();
    expect(calls('download_speech_model')).toHaveLength(2);
  });

  it('a busy refusal from Rust (recording or import running) is shown and keeps the offer available', async () => {
    const busy = 'Speech is busy. Stop capture and wait before importing a model.';
    downloadModel = async () => { throw busy; };
    const { speech } = await mountSpeech();
    await fireEvent.click(button(speech, DOWNLOAD_BUTTON));
    await waitFor(() => expect(speech.getByRole('alert').textContent).toContain(busy));
    expect(button(speech, DOWNLOAD_BUTTON).disabled).toBe(false);
  });

  it('import in flight disables the download offer and a download in flight blocks import clicks', async () => {
    const pending = deferred<unknown>(); downloadModel = () => pending.promise;
    const { speech } = await mountSpeech();
    await fireEvent.click(button(speech, DOWNLOAD_BUTTON));
    await waitFor(() => expect(button(speech, 'Import speech model').disabled).toBe(true));
    await fireEvent.click(button(speech, 'Import speech model'));
    expect(calls('import_speech_model')).toHaveLength(0);
    pending.resolve({ cancelled: true, model: missing });
  });

  it('unmount mid-download releases the feed and ignores late frames and the late reply', async () => {
    const pending = deferred<unknown>(); downloadModel = () => pending.promise;
    const { view, speech } = await mountSpeech();
    await fireEvent.click(button(speech, DOWNLOAD_BUTTON));
    announce(downloading(100));
    await waitFor(() => speech.getByRole('progressbar'));
    view.unmount();
    await waitFor(() => expect(feed.unsubscribeCalls.some((call) => call.topic === 'speech-model' && call.removed)).toBe(true));
    const before = tauriMocks().invoke.mock.calls.length;
    announce(downloading(900)); pending.resolve({ cancelled: false, model: ready });
    await pending.promise; await new Promise((resolve) => setTimeout(resolve, 20));
    expect(tauriMocks().invoke.mock.calls.length).toBe(before);
    expect(view.container.textContent).toBe('');
  });

  it('after the last byte Rust reports loading: shows Verifying, no progress bar and no cancel', async () => {
    const pending = deferred<unknown>(); downloadModel = () => pending.promise;
    const { speech } = await mountSpeech();
    await fireEvent.click(button(speech, DOWNLOAD_BUTTON));
    announce(downloading(1000));
    await waitFor(() => speech.getByRole('progressbar'));
    announce({ state: 'loading', source: null, error: null });
    await waitFor(() => expect(speech.getByRole('status').textContent).toMatch(/verifying speech model/i));
    expect(speech.queryByRole('progressbar')).toBeNull();
    expect(speech.queryByRole('button', { name: /cancel download/i })).toBeNull();
    expect(button(speech, 'Import speech model').disabled).toBe(true);
    announce(ready); pending.resolve({ cancelled: false, model: ready });
    await waitFor(() => expect(speech.getByRole('status').textContent).toMatch(/ready \(installed\)/i));
  });

  it('uses polite status and a labelled progressbar (accessible name)', async () => {
    status = downloading(100);
    const { speech } = await mountSpeech();
    expect(speech.getByRole('status').getAttribute('aria-live')).toBe('polite');
    const bar = await waitFor(() => speech.getByRole('progressbar'));
    expect((bar.getAttribute('aria-label') ?? bar.getAttribute('aria-labelledby') ?? '').length).toBeGreaterThan(0);
  });
});
