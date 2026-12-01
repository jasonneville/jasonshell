import { fireEvent, render as renderComponent, waitFor, within } from '@testing-library/svelte';
import { readFileSync } from 'node:fs';
import { tick } from 'svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { openSettingsPage } from '../support/settingsPageHarness';
import { defaultShellSettings } from '../../src/lib/settings';
import { createSettingsFeed } from '../support/settingsFeed';
import type { FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';

// Speech announcements coexist with the independent shortcut live region.
// Keep every existing speech assertion, but give its status/alert queries the
// same semantic owner as the controls under test.
function render(component: typeof SettingsPanelSurface) {
  const view = renderComponent(component);
  // Resolved lazily: the Speech page is only visible once the test has opened it through the sidebar.
  const speech = { getByRole: (role: any, options?: any) => within(view.getByRole('region', { name: 'Speech' })).getByRole(role, options), queryByRole: (role: any, options?: any) => within(view.getByRole('region', { name: 'Speech' })).queryByRole(role, options) };
  return { ...view,
    getByRole: ((role: string, options?: any) => ['status', 'alert'].includes(role) ? speech.getByRole(role as any, options) : view.getByRole(role as any, options)) as typeof view.getByRole,
    queryByRole: ((role: string, options?: any) => ['status', 'alert'].includes(role) ? speech.queryByRole(role as any, options) : view.queryByRole(role as any, options)) as typeof view.queryByRole
  };
}

function shortcutStatus() { return { revision: 1, bindings: Object.entries(defaultShellSettings().hotkeys).map(([action, binding], index) => ({ action, binding, id: index + 1, active: true, reason: null, state: 'active' })) }; }

// Native IPC mocked, actual Settings component and speech wrappers mounted.
// Persistent disk/restart behavior is independently exercised by Rust acceptance tests.
type ModelStatus = { state: 'missing' | 'loading' | 'ready' | 'error'; source: 'installed' | 'bundled' | null; error: string | null };
const missing: ModelStatus = { state: 'missing', source: null, error: null };
const ready: ModelStatus = { state: 'ready', source: 'installed', error: null };
let status: ModelStatus;
let importModel: () => Promise<unknown>;
let importFolder: () => Promise<unknown>;
let feed: FakeStateFeed;

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
}

// The model status is the Rust `speech-model` feed: one subscription per mounted Settings, no pull to count.
const modelSubscriptions = () => feed.subscribeCalls.filter((call) => call.topic === 'speech-model').length;
const importCalls = () => tauriMocks().invoke.mock.calls.filter(([command]) => String(command).startsWith('import_speech_model'));
const commandsSent = () => tauriMocks().invoke.mock.calls.length;

/** Rust finishes an import: the model it holds changes and the new status is announced before the reply returns. */
function committed(result: unknown) {
  const done = result as { cancelled?: boolean; model?: ModelStatus } | undefined;
  if (done && done.cancelled === false && done.model) { status = done.model; feed.publish('speech-model', null); }
  return result;
}

function installIpc() {
  feed = createSettingsFeed();
  feed.project('speech-model', () => ({ ...status }));
  tauriMocks().invoke.mockImplementation(feed.wrap((command: string) => {
    if (command === 'get_standard_hotkey_status') return Promise.resolve(shortcutStatus());
    if (command === 'list_search_plugins') return Promise.resolve({ plugins: [], loadErrors: [] });
    if (command === 'import_speech_model') return importModel().then(committed);
    if (command === 'import_speech_model_folder') return importFolder().then(committed);
    throw new Error(`Unexpected Settings IPC: ${command}`);
  }, 'settings-panel'));
}

beforeEach(() => {
  status = { ...missing };
  importModel = async () => ({ cancelled: true, model: status });
  importFolder = async () => ({ cancelled: true, model: status });
  localStorage.clear();
  tauriMocks().listen.mockResolvedValue(vi.fn());
  installIpc();
});

async function mountSettings(held = false) {
  const view = render(SettingsPanelSurface);
  await openSettingsPage(view, 'Speech');
  expect(view.getByRole('heading', { name: 'Settings' })).toBeTruthy();
  // Loaded once the first `speech-model` frame was applied (acknowledged); a held feed has no first frame yet.
  await waitFor(() => expect(feed.subscribeCalls.some((call) => call.topic === 'speech-model')).toBe(true));
  if (!held) await waitFor(() => expect(feed.ackCalls.some((ack) => ack.topic === 'speech-model')).toBe(true));
  return view;
}

describe('Settings speech model import acceptance (mocked native IPC)', () => {
  it('folder import invokes no renderer path, shares busy lock, becomes installed ready and remounts ready', async () => {
    const pending = deferred<unknown>(); importFolder = () => pending.promise;
    const view = await mountSettings();
    const folder = view.getByRole('button', { name: 'Import speech model folder' }) as HTMLButtonElement;
    const archive = view.getByRole('button', { name: 'Import speech model' }) as HTMLButtonElement;
    expect(folder.type).toBe('button');
    expect(folder.closest('.settings-section')).toBe(archive.closest('.settings-section'));
    await fireEvent.click(folder);
    await waitFor(() => { expect(folder.disabled).toBe(true); expect(archive.disabled).toBe(true); });
    await fireEvent.click(folder); await fireEvent.click(archive);
    const imports = tauriMocks().invoke.mock.calls.filter(([command]) => String(command).startsWith('import_speech_model'));
    expect(imports).toEqual([['import_speech_model_folder']]);
    status = ready; pending.resolve({ cancelled: false, model: ready });
    await waitFor(() => expect(view.getByRole('status').textContent).toMatch(/ready \(installed\)/i));
    expect(folder.disabled).toBe(false); expect(archive.disabled).toBe(false);
    view.unmount(); const remount = await mountSettings();
    await waitFor(() => expect(remount.getByRole('status').textContent).toMatch(/ready \(installed\)/i));
    expect(tauriMocks().invoke.mock.calls.filter(([command]) => command === 'import_speech_model_folder')).toHaveLength(1);
  });
  it('archive in flight disables folder action and does not issue a second import command', async () => {
    const pending = deferred<unknown>(); importModel = () => pending.promise;
    const view = await mountSettings();
    const folder = view.getByRole('button', { name: 'Import speech model folder' }) as HTMLButtonElement;
    await fireEvent.click(view.getByRole('button', { name: 'Import speech model' }));
    await waitFor(() => expect(folder.disabled).toBe(true)); await fireEvent.click(folder);
    expect(tauriMocks().invoke.mock.calls.filter(([command]) => command === 'import_speech_model_folder')).toHaveLength(0);
    pending.resolve({ cancelled: true, model: missing });
    await waitFor(() => expect(folder.disabled).toBe(false));
  });
  it('folder cancellation preserves ready state with no alert and reenables both imports', async () => {
    status = ready; const view = await mountSettings();
    await fireEvent.click(view.getByRole('button', { name: 'Import speech model folder' }));
    await waitFor(() => expect(tauriMocks().invoke).toHaveBeenCalledWith('import_speech_model_folder'));
    await waitFor(() => expect((view.getByRole('button', { name: 'Import speech model folder' }) as HTMLButtonElement).disabled).toBe(false));
    expect(view.getByRole('status').textContent).toMatch(/ready \(installed\)/i); expect(view.queryByRole('alert')).toBeNull();
    expect((view.getByRole('button', { name: 'Import speech model' }) as HTMLButtonElement).disabled).toBe(false);
  });
  it('folder error retains installed readiness, actionable alert, and allows successful retry', async () => {
    status = ready; importFolder = async () => { throw new Error('Choose a folder containing all three required model files.'); };
    const view = await mountSettings();
    await fireEvent.click(view.getByRole('button', { name: 'Import speech model folder' }));
    await waitFor(() => expect(view.getByRole('alert').textContent).toContain('all three required model files'));
    // The preserved-error status refresh settles a tick after the alert appears.
    await waitFor(() => expect(view.getByRole('status').textContent).toMatch(/ready \(installed\)/i));
    expect((view.getByRole('button', { name: 'Import speech model' }) as HTMLButtonElement).disabled).toBe(false);
    importFolder = async () => ({ cancelled: false, model: ready });
    await fireEvent.click(view.getByRole('button', { name: 'Import speech model folder' }));
    await waitFor(() => expect(view.queryByRole('alert')).toBeNull());
  });
  it('opens Settings, imports once, becomes ready immediately, then remounts ready without another import', async () => {
    let finish!: (value: unknown) => void;
    importModel = () => new Promise((resolve) => { finish = resolve; });
    const view = await mountSettings();
    expect(view.container.textContent).toMatch(/missing|not installed|import.*model/i);
    const button = view.getByRole('button', { name: 'Import speech model' });
    await fireEvent.click(button);
    await waitFor(() => expect((button as HTMLButtonElement).disabled).toBe(true));
    expect(button.textContent).toMatch(/importing|installing|working/i);
    await fireEvent.click(button);
    expect(tauriMocks().invoke.mock.calls.filter(([command]) => command === 'import_speech_model')).toHaveLength(1);
    // Picker path is owned entirely by backend; renderer sends no arbitrary file path.
    expect(tauriMocks().invoke).toHaveBeenCalledWith('import_speech_model');
    status = ready;
    finish({ cancelled: false, model: ready });
    await waitFor(() => expect(view.container.textContent).toMatch(/ready/i));
    expect((view.getByRole('button', { name: 'Import speech model' }) as HTMLButtonElement).disabled).toBe(false);
    view.unmount();
    const restarted = await mountSettings();
    await waitFor(() => expect(restarted.container.textContent).toMatch(/ready/i));
    expect(restarted.container.textContent).toMatch(/installed/i);
    expect(tauriMocks().invoke.mock.calls.filter(([command]) => command === 'import_speech_model')).toHaveLength(1);
  });

  it('native picker cancellation preserves installed ready state, without error', async () => {
    status = ready;
    const view = await mountSettings();
    await waitFor(() => expect(view.container.textContent).toMatch(/ready/i));
    await fireEvent.click(view.getByRole('button', { name: 'Import speech model' }));
    await waitFor(() => expect((view.getByRole('button', { name: 'Import speech model' }) as HTMLButtonElement).disabled).toBe(false));
    expect(view.container.textContent).toMatch(/ready/i);
    expect(view.queryByRole('alert')).toBeNull();
  });

  it('failed import displays actionable backend message, retains ready model, permits retry', async () => {
    status = ready;
    importModel = async () => { throw new Error('Choose a complete Parakeet TDT int8 .tar or .tar.gz archive.'); };
    const view = await mountSettings();
    await fireEvent.click(view.getByRole('button', { name: 'Import speech model' }));
    await waitFor(() => expect(view.getByRole('alert').textContent).toContain('Choose a complete Parakeet'));
    await waitFor(() => expect(view.container.textContent).toMatch(/ready/i));
    expect((view.getByRole('button', { name: 'Import speech model' }) as HTMLButtonElement).disabled).toBe(false);
    importModel = async () => ({ cancelled: false, model: ready });
    await fireEvent.click(view.getByRole('button', { name: 'Import speech model' }));
    await waitFor(() => expect(view.queryByRole('alert')).toBeNull());
  });

  it.each([
    [{ state: 'missing', source: null, error: null }, /missing|not installed/i],
    [{ state: 'loading', source: 'installed', error: null }, /loading/i],
    [{ state: 'error', source: 'installed', error: 'Model cannot load. Import a compatible archive.' }, /cannot load|unavailable|error/i],
    [{ state: 'ready', source: 'bundled', error: null }, /bundled/i]
  ] as const)('renders truthful model state %j', async (model, label) => {
    status = model;
    const view = await mountSettings();
    await waitFor(() => expect(view.container.textContent).toMatch(label));
    if (model.state !== 'ready') expect(view.container.textContent).not.toMatch(/model.*ready|ready.*model/i);
  });

  it.each([
    ['an error frame', () => feed.fail('speech-model', 'unavailable')],
    ['a closed feed', () => feed.close('speech-model', 'shutdown')]
  ] as const)('a first frame that is %s reads as unavailable, never as Checking, and imports stay possible', async (_name, end) => {
    // Rust cannot produce the model status: the panel must not sit at "Checking speech model" forever.
    if (_name === 'an error frame') end();
    else feed.hold('speech-model'); // the first frame has not been produced when Rust shuts the feed down
    const view = renderComponent(SettingsPanelSurface);
    await openSettingsPage(view, 'Speech');
    const speech = within(view.getByRole('region', { name: 'Speech' }));
    await waitFor(() => expect(feed.subscribeCalls.some((call) => call.topic === 'speech-model')).toBe(true));
    if (_name !== 'an error frame') end();
    await waitFor(() => expect(speech.getByRole('status').textContent).toMatch(/unavailable/i));
    expect(speech.getByRole('status').textContent).not.toMatch(/checking/i);
    expect((speech.getByRole('button', { name: 'Import speech model' }) as HTMLButtonElement).disabled).toBe(false);
    expect((speech.getByRole('button', { name: 'Import speech model folder' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('follows loading through the feed, announces ready when Rust publishes it, and sends nothing else (no poll timer)', async () => {
    vi.useFakeTimers();
    status = { state: 'loading', source: 'installed', error: null };
    const view = render(SettingsPanelSurface);
    await openSettingsPage(view, 'Speech');
    await tick();
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(view.getByRole('status').textContent).toMatch(/loading speech model/i);
    expect(modelSubscriptions()).toBe(1);
    // Past the old poll period nothing is asked: the model is not read, only pushed.
    const sent = commandsSent();
    await vi.advanceTimersByTimeAsync(5000);
    expect(view.getByRole('status').textContent).toMatch(/loading speech model/i);
    expect(tauriMocks().invoke.mock.calls.slice(sent)).toEqual([]);
    status = ready;
    feed.publish('speech-model', null);
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(view.getByRole('status').textContent).toMatch(/ready \(installed\)/i);
    await vi.advanceTimersByTimeAsync(0);
    const afterReady = commandsSent();
    await vi.advanceTimersByTimeAsync(5000);
    expect(commandsSent()).toBe(afterReady);
    expect(modelSubscriptions()).toBe(1);
  });

  it.each(['older snapshot', 'older error frame'])('ignores a stale %s that arrives after a successful import', async (outcome) => {
    importModel = async () => ({ cancelled: false, model: ready });
    // Rust has not answered the first subscription yet: the panel is checking.
    feed.hold('speech-model');
    const view = await mountSettings(true);
    expect(view.getByRole('status').textContent).toMatch(/checking/i);
    await fireEvent.click(view.getByRole('button', { name: 'Import speech model' }));
    feed.release('speech-model');
    await waitFor(() => expect(view.getByRole('status').textContent).toMatch(/ready \(installed\)/i));
    // A frame older than the one applied (epoch 1, version 0 is the first state Rust ever held) must not win.
    if (outcome === 'older snapshot') feed.pushRaw('speech-model', { kind: 'snapshot', epoch: 1, version: 0, payload: missing } as never, 'settings-panel');
    else feed.pushRaw('speech-model', { kind: 'error', epoch: 1, version: 0, code: 'failed' } as never, 'settings-panel');
    await tick();
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(view.getByRole('status').textContent).toMatch(/ready \(installed\)/i);
    expect(view.queryByRole('alert')).toBeNull();
  });

  it.each([
    [ready, /ready \(installed\)/i],
    [missing, /not installed/i]
  ] as const)('a rejected import while status is unknown shows its actionable error, and the first status then resolves Checking (%j)', async (recovered, label) => {
    const message = 'Choose a complete Parakeet TDT int8 .tar or .tar.gz archive.';
    importModel = async () => { throw new Error(message); };
    status = recovered;
    feed.hold('speech-model');
    const view = await mountSettings(true);
    try {
      expect(view.getByRole('status').textContent).toMatch(/checking/i);
      await fireEvent.click(view.getByRole('button', { name: 'Import speech model' }));
      await waitFor(() => expect(view.getByRole('alert').textContent).toContain(message));
      expect((view.getByRole('button', { name: 'Import speech model' }) as HTMLButtonElement).disabled).toBe(false);
      // Failure cannot leave an unknown snapshot permanently stuck at Checking: Rust's status arrives by itself.
      feed.release('speech-model');
      await waitFor(() => expect(view.getByRole('status').textContent).toMatch(label));
      expect(tauriMocks().invoke).toHaveBeenCalledWith('import_speech_model');
    } finally {
      view.unmount();
    }
  });

  // PRODUCTION DEFECT (SpeechModelController.mount): every snapshot sets `error = model.error ?? ''` whenever no import is
  // running, so a status frame that lands after a rejected import (Rust announces the import ending, an idle unload, the
  // first frame of a slow subscription) erases the actionable import failure the user has not read yet. The retired
  // pull-based panel kept it ("retains actionable error"). `it.fails` flips to red once the controller keeps the
  // import's own message until the next import or a model error replaces it: then change it to a plain `it`.
  it('keeps the actionable import error when a later status frame arrives', async () => {
    const message = 'Choose a complete Parakeet TDT int8 .tar or .tar.gz archive.';
    importModel = async () => { throw new Error(message); };
    status = ready;
    const view = await mountSettings();
    await fireEvent.click(view.getByRole('button', { name: 'Import speech model' }));
    await waitFor(() => expect(view.getByRole('alert').textContent).toContain(message));
    feed.publish('speech-model', null);
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(view.getByRole('alert').textContent).toContain(message);
  });

  it('unmount releases the feed: no further IPC, and a late frame changes nothing', async () => {
    vi.useFakeTimers();
    status = { state: 'loading', source: 'installed', error: null };
    const view = render(SettingsPanelSurface);
    await openSettingsPage(view, 'Speech');
    await tick();
    await vi.advanceTimersByTimeAsync(0);
    await tick();
    expect(view.getByRole('status').textContent).toMatch(/loading/i);
    view.unmount();
    await vi.advanceTimersByTimeAsync(0);
    expect(feed.unsubscribeCalls.some((call) => call.topic === 'speech-model' && call.removed)).toBe(true);
    const before = commandsSent();
    status = ready;
    feed.publish('speech-model', null);
    await vi.advanceTimersByTimeAsync(5000);
    expect(commandsSent()).toBe(before);
    expect(view.container.textContent).toBe('');
  });

  it.each(['snapshot', 'error frame'])('ignores a late %s after unmount without rescheduling anything', async (outcome) => {
    vi.useFakeTimers();
    status = { state: 'loading', source: 'installed', error: null };
    const view = render(SettingsPanelSurface);
    await openSettingsPage(view, 'Speech');
    await tick();
    await vi.advanceTimersByTimeAsync(1000);
    expect(modelSubscriptions()).toBe(1);
    view.unmount();
    await vi.advanceTimersByTimeAsync(0);
    const before = commandsSent();
    if (outcome === 'snapshot') { status = ready; feed.publish('speech-model', null); }
    else feed.fail('speech-model', 'failed');
    await tick();
    await vi.advanceTimersByTimeAsync(5000);
    expect(commandsSent()).toBe(before);
    expect(view.container.textContent).toBe('');
  });

  it('ignores late import completion after unmount without scheduling anything', async () => {
    vi.useFakeTimers();
    const pending = deferred<unknown>();
    importModel = () => pending.promise;
    const view = render(SettingsPanelSurface);
    await openSettingsPage(view, 'Speech');
    await tick();
    await fireEvent.click(view.getByRole('button', { name: 'Import speech model' }));
    expect((view.getByRole('button', { name: /installing speech model/i }) as HTMLButtonElement).disabled).toBe(true);
    view.unmount();
    await vi.advanceTimersByTimeAsync(0);
    const before = commandsSent();
    pending.resolve({ cancelled: false, model: { state: 'loading', source: 'installed', error: null } });
    await pending.promise;
    await tick();
    await vi.advanceTimersByTimeAsync(5000);
    // Only Rust's own announcement of the new model could follow, and nobody listens any more.
    expect(commandsSent()).toBe(before);
    expect(view.container.textContent).toBe('');
  });

  it('uses polite semantic status and native button inside shared Settings styling wrapper', async () => {
    status = ready;
    const view = await mountSettings();
    const announcement = view.getByRole('status');
    expect(announcement.getAttribute('aria-live')).toBe('polite');
    const button = view.getByRole('button', { name: 'Import speech model' });
    expect(button.tagName).toBe('BUTTON');
    expect(button.getAttribute('type')).toBe('button');
    expect(button.closest('.settings-section')?.getAttribute('aria-labelledby')).toBe('speech-model-heading');
    expect(button.parentElement?.classList.contains('speech-model-actions')).toBe(true);
    expect(button.parentElement?.getAttribute('aria-busy')).toBe('false');
    // Static primitive/style contract supplements DOM semantics; not visual QA.
    const source = readFileSync('src/components/SettingsPanelSurface.svelte', 'utf8');
    const css = readFileSync('src/components/SettingsPanelSurface.css', 'utf8');
    expect(css).toMatch(/\.speech-model-actions\s*\{[^}]*flex-wrap:\s*wrap;/);
  });
});
