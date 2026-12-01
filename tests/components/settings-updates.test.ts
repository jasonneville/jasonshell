import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { tick } from 'svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { openSettingsPage } from '../support/settingsPageHarness';
import type { ErrorCode, UpdaterStatus } from '../../src/ipc/bindings';
import { createMockEvents } from '../support/mockIpc';
import type { FakeStateFeed } from '../support/mockStateFeed';
import { createSettingsFeed } from '../support/settingsFeed';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

type State<K extends UpdaterStatus['state']> = Extract<UpdaterStatus, { state: K }>;
type Reply = UpdaterStatus | Promise<UpdaterStatus>;

// The status is the Rust `updater` feed (its first frame is the current status): there is no status command to count.
const UPDATER = ['check_for_update', 'download_update', 'cancel_update', 'install_update'];
const idle: State<'idle'> = { state: 'idle', currentVersion: '0.1.0' };
const upToDate: State<'upToDate'> = { state: 'upToDate', currentVersion: '0.1.0' };
const available: State<'available'> = {
  state: 'available', currentVersion: '0.1.0', version: '0.2.0', notes: 'Faster search.\n\nFixed two bugs.', sizeBytes: null
};
const downloading: State<'downloading'> = { state: 'downloading', currentVersion: '0.1.0', version: '0.2.0', downloadedBytes: 0, totalBytes: null };
const ready: State<'readyToInstall'> = { state: 'readyToInstall', currentVersion: '0.1.0', version: '0.2.0' };
const MIB = 1024 * 1024;

let status: UpdaterStatus;
let replies: Record<string, () => Reply>;
let events: ReturnType<typeof createMockEvents>;
let feed: FakeStateFeed;
/** Rust refuses the `updater` subscription (the unauthorized caller case of the retired status read). */
let subscribeError: unknown = null;
let subscribeAttempts = 0;

/** Rust's machine moves to `next` and notifies the feed in the same step; a command reply is never the state. */
const rust = <T extends UpdaterStatus>(next: T): T => { status = next; feed.publish('updater', next); return next; };

beforeEach(() => {
  localStorage.clear();
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  vi.spyOn(console, 'error').mockImplementation(() => undefined);
  status = idle;
  replies = {};
  subscribeError = null;
  subscribeAttempts = 0;
  events = createMockEvents();
  feed = createSettingsFeed();
  feed.project('updater', () => status);
  tauriMocks().listen.mockImplementation(events.listen);
  const server = feed.wrap(async (command: string) => {
    if (replies[command]) return replies[command]();
    if (command === 'get_standard_hotkey_status') return { revision: 1, bindings: [] };
    if (command === 'list_search_plugins') return { plugins: [], loadErrors: [] };
    if (command === 'hide_settings_panel') return undefined;
    throw new Error(`Unexpected Settings IPC: ${command}`);
  }, 'settings-panel');
  tauriMocks().invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (command === 'subscribe_state' && args?.topic === 'updater') {
      subscribeAttempts += 1;
      if (subscribeError) throw subscribeError;
    }
    return server(command, args);
  });
});

const calls = (command?: string) =>
  tauriMocks().invoke.mock.calls.filter(([name]) => (command ? name === command : UPDATER.includes(String(name))));
const hidden = () => tauriMocks().invoke.mock.calls.some(([name]) => name === 'hide_settings_panel');
const settle = () => new Promise((resolve) => setTimeout(resolve, 20));
const activeId = () => (document.activeElement as HTMLElement).id;

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((ok) => { resolve = ok; });
  return { promise, resolve };
}

async function mount(initial: UpdaterStatus = status) {
  status = initial;
  const view = render(SettingsPanelSurface);
  await openSettingsPage(view, 'Updates & power');
  const region = view.getByRole('region', { name: 'Updates' });
  await waitFor(() => expect(subscribeAttempts).toBe(1));
  await waitFor(() => expect(region.textContent).not.toMatch(/reading update status/i));
  const section = within(region);
  return {
    view, region, section,
    live: () => section.getByRole('status').textContent ?? '',
    button: (name: string) => section.getByRole('button', { name }) as HTMLButtonElement,
    labels: () => section.queryAllByRole('button').map((button) => button.textContent?.trim()),
    push: async (next: UpdaterStatus) => {
      rust(next);
      await tick();
    }
  };
}

describe('Settings Updates: truthful states', () => {
  it('only follows the status feed on mount and never checks by itself', async () => {
    const { live, region, labels } = await mount(idle);
    await settle();
    expect(calls().map(([name]) => name)).toEqual([]);
    expect(subscribeAttempts).toBe(1);
    expect(region.textContent).toContain('0.1.0');
    expect(live()).toMatch(/only when you/i);
    expect(labels()).toEqual(['Check for updates']);
  });

  it('shows a disabled build with its plain reason and no actions', async () => {
    const message = 'Updates are not set up in this build: no update public key or server was configured.';
    const { live, labels } = await mount({ state: 'disabled', currentVersion: '0.1.0', reason: 'not-configured', message });
    expect(live()).toMatch(/no update source/i);
    expect(live()).toContain(message);
    expect(labels()).toEqual([]);
  });

  it('says JasonShell is up to date and can check again', async () => {
    const { live, labels } = await mount(upToDate);
    expect(live()).toMatch(/up to date/i);
    expect(labels()).toEqual(['Check for updates']);
  });

  it('renders release notes as text only, in a keyboard-scrollable region', async () => {
    const notes = '<img src=x onerror="window.__pwned=1"><b>Bold</b>\n[link](https://example.com)';
    const { region, section, labels, live } = await mount({ ...available, notes, sizeBytes: 12 * MIB });
    expect(live()).toContain('0.2.0');
    const box = section.getByRole('region', { name: /release notes/i });
    expect(box.textContent).toBe(notes);
    expect(region.querySelector('img, b, a')).toBeNull();
    expect(box.tabIndex).toBe(0);
    expect(region.textContent).toContain('12.0 MB');
    expect(labels()).toEqual(['Download update', 'Check for updates']);
  });

  it('omits the notes region when there are none', async () => {
    const { section } = await mount({ ...available, notes: '  \n ' });
    expect(section.queryByRole('region', { name: /release notes/i })).toBeNull();
  });

  it('shows measured progress outside the live region, and an indeterminate bar for an unknown size', async () => {
    const { section, region, live, push } = await mount({ ...downloading, downloadedBytes: 5 * MIB, totalBytes: 20 * MIB });
    const bar = () => section.getByRole('progressbar') as HTMLProgressElement;
    expect(bar().value / bar().max).toBeCloseTo(0.25);
    expect(region.textContent).toContain('5.0 MB of 20.0 MB (25%)');
    expect(live()).not.toMatch(/MB|%/);
    const announced = live();
    await push({ ...downloading, downloadedBytes: 10 * MIB, totalBytes: 20 * MIB });
    expect(region.textContent).toContain('(50%)');
    expect(live()).toBe(announced);
    await push({ ...downloading, downloadedBytes: MIB, totalBytes: null });
    expect(bar().hasAttribute('value')).toBe(false);
    expect(region.textContent).toContain('1.0 MB downloaded');
  });

  it('reports an install that did not finish last time and offers a new check', async () => {
    const message = 'The last update did not finish installing; JasonShell is still on the previous version.';
    const { live, labels } = await mount({ state: 'error', currentVersion: '0.1.0', code: 'install-incomplete', message });
    expect(live()).toMatch(/last update was not installed/i);
    expect(live()).toContain(message);
    expect(labels()).toEqual(['Check for updates']);
  });

  it.each<[ErrorCode, RegExp]>([
    ['network', /not reached/i], ['verification-failed', /discarded/i], ['size-mismatch', /discarded/i], ['downgrade-refused', /refused/i],
    ['prerelease-refused', /refused/i], ['insecure-download-url', /refused/i], ['invalid-version', /refused/i], ['too-large', /refused/i], ['failed', /failed/i]
  ])('names the %s error plainly with its fixed message', async (code, headline) => {
    const { live, labels } = await mount({ state: 'error', currentVersion: '0.1.0', code, message: 'Fixed native text.' });
    expect(live()).toMatch(headline);
    expect(live()).toContain('Fixed native text.');
    expect(labels()).toEqual(['Check for updates']);
  });

  it('cannot act while installing', async () => {
    const { live, labels } = await mount({ state: 'installing', currentVersion: '0.1.0', version: '0.2.0' });
    expect(live()).toMatch(/closing jasonshell.*0\.2\.0/i);
    expect(labels()).toEqual([]);
  });

  it('a failed status subscription is an error with a retry, not a guess', async () => {
    subscribeError = { code: 'unauthorized', message: 'Unauthorized Settings instance' };
    const { button, labels, live } = await mount();
    expect(live()).toMatch(/could not read/i);
    expect(labels()).toEqual(['Try again']);
    subscribeError = null;
    await fireEvent.click(button('Try again'));
    await waitFor(() => expect(labels()).toEqual(['Check for updates']));
    expect(calls('check_for_update')).toEqual([]);
  });

  it('a first frame that is an error frame is a failed read with a retry, and the next snapshot recovers it', async () => {
    feed.fail('updater', 'unavailable');
    const { view, live, labels } = await mount();
    expect(live()).toMatch(/could not read/i);
    expect(labels()).toEqual(['Try again']);
    expect(view.getByRole('heading', { name: 'Power' })).toBeTruthy();
    feed.clearFailures();
    rust(idle);
    await waitFor(() => expect(labels()).toEqual(['Check for updates']));
  });

  it('a malformed snapshot is a failed read and leaves the rest of Settings working', async () => {
    const { view, live } = await mount({ nonsense: true } as unknown as UpdaterStatus);
    expect(live()).toMatch(/could not read/i);
    expect(view.getByRole('heading', { name: 'Power' })).toBeTruthy();
  });
});

describe('Settings Updates: check and download', () => {
  it('checks once for repeated clicks, keeps focus on the busy button, and can be cancelled', async () => {
    const pending = deferred<UpdaterStatus>();
    replies.check_for_update = () => { rust({ state: 'checking' }); return pending.promise; };
    replies.cancel_update = () => rust(idle);
    const { button, live, labels } = await mount(idle);
    const check = button('Check for updates');
    check.focus();
    await fireEvent.click(check);
    await fireEvent.click(check);
    expect(calls('check_for_update')).toHaveLength(1);
    expect(live()).toMatch(/checking for updates/i);
    expect(document.activeElement).toBe(check);
    expect(check.getAttribute('aria-busy')).toBe('true');
    const cancel = button('Cancel');
    cancel.focus();
    await fireEvent.click(cancel);
    await fireEvent.click(cancel);
    expect(calls('cancel_update')).toHaveLength(1);
    await waitFor(() => expect(labels()).toEqual(['Check for updates']));
    // The focused control went away: focus lands on the section heading, never on <body>.
    await waitFor(() => expect(activeId()).toBe('updates-heading'));
    pending.resolve(idle);
    await settle();
  });

  it('never lets a superseded check reply overwrite newer state', async () => {
    const first = deferred<UpdaterStatus>();
    const second = deferred<UpdaterStatus>();
    replies.check_for_update = () => { rust({ state: 'checking' }); return first.promise; };
    replies.cancel_update = () => rust(idle);
    const { button, live } = await mount(idle);
    await fireEvent.click(button('Check for updates'));
    await fireEvent.click(button('Cancel'));
    await waitFor(() => expect(button('Check for updates').getAttribute('aria-busy')).toBeNull());
    // Let the cancel command settle too: a second check is refused while a cancel is still in flight.
    await settle();
    replies.check_for_update = () => { rust({ state: 'checking' }); return second.promise; };
    await fireEvent.click(button('Check for updates'));
    // The superseded check settles late: its reply is not state, so the second check stays what the panel shows.
    first.resolve(upToDate);
    await settle();
    expect(live()).toMatch(/checking for updates/i);
    rust(available);
    second.resolve(available);
    await waitFor(() => expect(live()).toContain('Version 0.2.0 is available'));
  });

  it('a cancelled download that settles late changes nothing, and an older snapshot cannot revive it', async () => {
    const pending = deferred<UpdaterStatus>();
    replies.download_update = () => { rust(downloading); return pending.promise; };
    replies.cancel_update = () => rust(available);
    const { button, labels } = await mount(available);
    await fireEvent.click(button('Download update'));
    await fireEvent.click(button('Cancel'));
    await waitFor(() => expect(labels()).toEqual(['Download update', 'Check for updates']));
    // An older snapshot (the first state Rust held, epoch 1 version 0) arrives after the cancel, and the download
    // command settles late with a reply that is not state: neither brings the download back.
    feed.pushRaw('updater', { kind: 'snapshot', epoch: 1, version: 0, payload: ready } as never, 'settings-panel');
    pending.resolve(ready);
    await settle();
    expect(labels()).toEqual(['Download update', 'Check for updates']);
    expect(subscribeAttempts).toBe(1);
  });

  it('a newer frame wins over an older frame that arrives after it', async () => {
    const view = render(SettingsPanelSurface);
    await openSettingsPage(view, 'Updates & power');
    const section = within(view.getByRole('region', { name: 'Updates' }));
    await waitFor(() => expect(section.getByRole('status').textContent).toMatch(/only when you/i));
    rust(available);
    await waitFor(() => expect(section.getByRole('status').textContent).toContain('Version 0.2.0 is available'));
    feed.pushRaw('updater', { kind: 'snapshot', epoch: 1, version: 0, payload: idle } as never, 'settings-panel');
    await settle();
    expect(section.getByRole('status').textContent).toContain('Version 0.2.0 is available');
  });

  it('downloads exactly the offered version and follows frames to ready', async () => {
    const pending = deferred<UpdaterStatus>();
    replies.download_update = () => { rust(downloading); return pending.promise; };
    const { button, live, labels, push, region } = await mount(available);
    const download = button('Download update');
    download.focus();
    await fireEvent.click(download);
    await fireEvent.click(download);
    expect(calls('download_update').map(([, args]) => args)).toEqual([{ version: '0.2.0' }]);
    expect(document.activeElement).toBe(download);
    expect(labels()).toEqual(['Download update', 'Cancel']);
    await push({ ...downloading, downloadedBytes: MIB, totalBytes: 2 * MIB });
    expect(region.textContent).toContain('(50%)');
    await push(ready);
    pending.resolve(ready);
    await waitFor(() => expect(live()).toContain('Version 0.2.0 is ready to install'));
    expect(region.textContent).toMatch(/nothing installs until you confirm/i);
    expect(labels()).toEqual(['Install update', 'Discard download']);
    await waitFor(() => expect(activeId()).toBe('updates-heading'));
    expect(calls('install_update')).toEqual([]);
  });

  it('a refused command shows the native reason and re-reads the real state', async () => {
    replies.download_update = () => Promise.reject({ code: 'stale', message: 'The available update changed. Check for updates again.' });
    const { button, section, live } = await mount(available);
    // Rust moved on without the panel hearing about it yet: the re-read (a fresh subscription) finds out.
    status = idle;
    await fireEvent.click(button('Download update'));
    await waitFor(() => expect(section.getByRole('alert').textContent).toContain('The available update changed.'));
    await waitFor(() => expect(live()).toMatch(/only when you/i));
    expect(subscribeAttempts).toBe(2);
    replies.check_for_update = () => rust(upToDate);
    await fireEvent.click(button('Check for updates'));
    await waitFor(() => expect(section.queryByRole('alert')).toBeNull());
  });

  it('does not show raw internal error text', async () => {
    replies.check_for_update = () => Promise.reject(new Error('https://internal.example/secret failed'));
    const { button, section } = await mount(idle);
    await fireEvent.click(button('Check for updates'));
    await waitFor(() => expect(section.getByRole('alert').textContent).toMatch(/could not check/i));
    expect(section.getByRole('alert').textContent).not.toContain('internal.example');
  });

  it('a stalled feed resubscribes by itself and keeps showing the current status', async () => {
    const { live, button } = await mount(idle);
    feed.close('updater', 'stalled', 'settings-panel');
    await waitFor(() => expect(subscribeAttempts).toBe(2));
    rust(upToDate);
    await waitFor(() => expect(live()).toMatch(/up to date/i));
    expect(button('Check for updates')).toBeTruthy();
  });

  it('releases the feed and ignores late replies after unmount', async () => {
    const pending = deferred<UpdaterStatus>();
    replies.check_for_update = () => { rust({ state: 'checking' }); return pending.promise; };
    const { view, button } = await mount(idle);
    expect(feed.subscribers('updater')).toEqual([{ label: 'settings-panel', owner: expect.any(Number) }]);
    await fireEvent.click(button('Check for updates'));
    view.unmount();
    await waitFor(() => expect(feed.subscribers('updater')).toEqual([]));
    expect(feed.unsubscribeCalls.some((call) => call.topic === 'updater' && call.removed)).toBe(true);
    pending.resolve(available);
    await settle();
    expect(subscribeAttempts).toBe(1);
  });
});

describe('Settings Updates: install confirmation', () => {
  async function openConfirm() {
    const mounted = await mount(ready);
    const trigger = mounted.button('Install update');
    trigger.focus();
    await fireEvent.click(trigger);
    const dialog = await mounted.view.findByRole('alertdialog');
    return { ...mounted, trigger, dialog, controls: within(dialog) };
  }

  it('states the consequences, focuses Cancel first, and does nothing until confirmed', async () => {
    const { dialog, controls } = await openConfirm();
    expect(dialog.textContent).toContain('0.2.0');
    expect(dialog.textContent).toMatch(/jasonshell will close/i);
    expect(dialog.textContent).toMatch(/unsaved work[^.]*\blost/i);
    await waitFor(() => expect(document.activeElement).toBe(controls.getByRole('button', { name: 'Cancel' })));
    expect(controls.getAllByRole('button')[0].textContent?.trim()).toBe('Cancel');
    expect(calls('install_update')).toEqual([]);
  });

  it.each(['Cancel', 'Escape', 'Escape on the page'])('%s closes only the dialog and returns focus', async (way) => {
    const { view, trigger, controls } = await openConfirm();
    const cancel = controls.getByRole('button', { name: 'Cancel' });
    await waitFor(() => expect(document.activeElement).toBe(cancel));
    if (way === 'Cancel') await fireEvent.click(cancel);
    else await fireEvent.keyDown(way === 'Escape' ? cancel : document.body, { key: 'Escape' });
    await waitFor(() => expect(view.queryByRole('alertdialog')).toBeNull());
    await waitFor(() => expect(document.activeElement).toBe(trigger));
    expect(calls('install_update')).toEqual([]);
    expect(hidden()).toBe(false);
  });

  it('a held Escape does not close the dialog', async () => {
    const { view, controls } = await openConfirm();
    await fireEvent.keyDown(controls.getByRole('button', { name: 'Cancel' }), { key: 'Escape', repeat: true });
    expect(view.queryByRole('alertdialog')).not.toBeNull();
    expect(hidden()).toBe(false);
  });

  it('sends the confirmed version once, then shows the installing state and stays open', async () => {
    const pending = deferred<UpdaterStatus>();
    replies.install_update = () => pending.promise;
    const { view, controls, live, button } = await openConfirm();
    const confirm = controls.getByRole('button', { name: 'Close and install' });
    await fireEvent.click(confirm);
    await fireEvent.click(confirm);
    expect(calls('install_update').map(([, args]) => args)).toEqual([{ confirmedVersion: '0.2.0' }]);
    expect(button('Install update').getAttribute('aria-busy')).toBe('true');
    expect(button('Discard download').disabled).toBe(true);
    pending.resolve(rust({ state: 'installing', currentVersion: '0.1.0', version: '0.2.0' }));
    await waitFor(() => expect(live()).toMatch(/closing jasonshell/i));
    await fireEvent.keyDown(window, { key: 'Escape' });
    await fireEvent.click(view.getByRole('button', { name: 'Close settings' }));
    expect(hidden()).toBe(false);
  });

  it('a refused install keeps the download and allows a fresh confirmation', async () => {
    replies.install_update = () => Promise.reject({ code: 'unavailable', message: 'JasonShell could not start its exit right now.' });
    const { view, section, controls, button, labels } = await openConfirm();
    await fireEvent.click(controls.getByRole('button', { name: 'Close and install' }));
    await waitFor(() => expect(section.getByRole('alert').textContent).toContain('could not start its exit'));
    expect(labels()).toEqual(['Install update', 'Discard download']);
    await waitFor(() => expect(button('Install update').getAttribute('aria-busy')).toBeNull());
    await fireEvent.click(button('Install update'));
    expect(await view.findByRole('alertdialog')).toBeTruthy();
  });

  it('withdraws the dialog when the download expires underneath it', async () => {
    const { view, push, live } = await openConfirm();
    await push(available);
    await waitFor(() => expect(view.queryByRole('alertdialog')).toBeNull());
    expect(live()).toContain('Version 0.2.0 is available');
    expect(calls('install_update')).toEqual([]);
    await waitFor(() => expect(activeId()).toBe('updates-heading'));
  });

  it('discards the download without asking to install', async () => {
    replies.cancel_update = () => rust(available);
    const { button, labels } = await mount(ready);
    await fireEvent.click(button('Discard download'));
    await waitFor(() => expect(labels()).toEqual(['Download update', 'Check for updates']));
    expect(calls('install_update')).toEqual([]);
  });

  it('cancelling keeps an unsaved theme draft', async () => {
    const { view, button } = await mount(ready);
    await openSettingsPage(view, 'Appearance');
    await fireEvent.click(view.getByRole('button', { name: 'Create copy' }));
    const name = (await view.findByRole('textbox', { name: 'Theme name' })) as HTMLInputElement;
    await fireEvent.input(name, { target: { value: 'Unsaved name' } });
    await openSettingsPage(view, 'Updates & power');
    await fireEvent.click(button('Install update'));
    await fireEvent.click(within(await view.findByRole('alertdialog')).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(view.queryByRole('alertdialog')).toBeNull());
    expect(name.value).toBe('Unsaved name');
  });

  it('does not stack its dialog on an open theme prompt', async () => {
    const { view, section, button } = await mount(ready);
    await openSettingsPage(view, 'Appearance');
    await fireEvent.click(view.getByRole('button', { name: 'Create copy' }));
    await fireEvent.input(await view.findByRole('textbox', { name: 'Theme name' }), { target: { value: 'Unsaved name' } });
    await fireEvent.click(view.getByRole('combobox', { name: 'Theme' }));
    await fireEvent.click(view.getByRole('option', { name: /Base Light/, hidden: true }));
    const prompt = await view.findByRole('alertdialog');
    expect(prompt.textContent).toContain('Discard theme draft?');
    await openSettingsPage(view, 'Updates & power');
    await fireEvent.click(button('Install update'));
    expect(view.getAllByRole('alertdialog')).toEqual([prompt]);
    expect(section.getByRole('alert').textContent).toMatch(/theme prompt/i);
    expect(calls('install_update')).toEqual([]);
  });
});

describe('Settings Updates: recovery', () => {
  const unauthorized = { code: 'unauthorized', message: 'Unauthorized Settings instance' };

  it.each<[string, UpdaterStatus, string, string]>([
    ['check', idle, 'check_for_update', 'Check for updates'],
    ['download', available, 'download_update', 'Download update']
  ])('a refused %s whose re-read also fails never sticks in progress', async (_name, initial, command, label) => {
    const { button, live, labels, region } = await mount(initial);
    replies[command] = () => Promise.reject({ code: 'stale', message: 'The state changed. Try again.' });
    subscribeError = unauthorized;
    await fireEvent.click(button(label));
    await waitFor(() => expect(live()).toMatch(/could not read/i));
    expect(labels()).toEqual(['Try again']);
    expect(region.querySelector('progress')).toBeNull();
    subscribeError = null;
    await fireEvent.click(button('Try again'));
    await waitFor(() => expect(button(label).getAttribute('aria-busy')).toBeNull());
    expect(live()).not.toMatch(/could not read/i);
  });

  it('an overtaken check whose re-read fails does not stay in checking', async () => {
    const pending = deferred<UpdaterStatus>();
    const { button, live, labels } = await mount(idle);
    replies.check_for_update = () => { rust({ state: 'checking' }); return pending.promise; };
    await fireEvent.click(button('Check for updates'));
    replies.cancel_update = () => Promise.reject(unauthorized);
    subscribeError = unauthorized;
    await fireEvent.click(button('Cancel'));
    pending.resolve(upToDate);
    await waitFor(() => expect(live()).toMatch(/could not read/i));
    await settle();
    expect(labels()).toEqual(['Try again']);
    subscribeError = null;
    status = idle;
    await fireEvent.click(button('Try again'));
    await waitFor(() => expect(labels()).toEqual(['Check for updates']));
  });

  it('an error frame is recovered by the next snapshot', async () => {
    const { labels, live, push } = await mount(idle);
    feed.fail('updater', 'unavailable');
    await waitFor(() => expect(feed.ackCalls.some((ack) => ack.topic === 'updater' && ack.version > 0)).toBe(true));
    // The status stays what was last known while an error frame is outstanding; the next snapshot clears it.
    feed.clearFailures();
    await push(available);
    await waitFor(() => expect(live()).toContain('Version 0.2.0 is available'));
    expect(labels()).toEqual(['Download update', 'Check for updates']);
  });

  // PRODUCTION DEFECT (UpdatesController): `confirmingVersion` is withdrawn only by a snapshot that no longer matches the
  // confirmed download. When the feed ends or errors (status closed/error), `readFailed` hides the real state but the
  // install dialog stays open, so "Close and install" remains confirmable on an unknown status. The retired pull-based
  // panel withdrew it on a failed re-read ("a failed re-read withdraws an open confirmation"). `it.fails` flips to red once
  // the controller withdraws the dialog when `readFailed` becomes true: then turn it into a plain `it`.
  it('a feed that ends withdraws an open confirmation', async () => {
    const mounted = await mount(ready);
    const trigger = mounted.button('Install update');
    trigger.focus();
    await fireEvent.click(trigger);
    await mounted.view.findByRole('alertdialog');
    // Rust shuts the feed down: the status is no longer known, and an install must not stay confirmable on a guess.
    feed.close('updater', 'shutdown', 'settings-panel');
    await waitFor(() => expect(mounted.live()).toMatch(/could not read/i));
    await waitFor(() => expect(mounted.view.queryByRole('alertdialog')).toBeNull());
    expect(calls('install_update')).toEqual([]);
  });

  it('retries a failed read once at a time and keeps focus on the busy button', async () => {
    subscribeError = unauthorized;
    const { button, labels } = await mount();
    subscribeError = null;
    feed.hold('updater');
    const retry = button('Try again');
    retry.focus();
    await fireEvent.click(retry);
    await fireEvent.click(retry);
    expect(subscribeAttempts).toBe(2);
    expect(retry.getAttribute('aria-busy')).toBe('true');
    expect(document.activeElement).toBe(retry);
    feed.release('updater');
    await waitFor(() => expect(labels()).toEqual(['Check for updates']));
  });

  it('a command reply never overwrites a frame that arrived while it was pending', async () => {
    const pending = deferred<UpdaterStatus>();
    const { button, live, push } = await mount(idle);
    replies.check_for_update = () => pending.promise;
    await fireEvent.click(button('Check for updates'));
    await push(available);
    pending.resolve(upToDate);
    await settle();
    expect(live()).toContain('Version 0.2.0 is available');
  });

  it('does not re-read when the reply only repeats the latest frame', async () => {
    const pending = deferred<UpdaterStatus>();
    const { button, push } = await mount(idle);
    replies.check_for_update = () => pending.promise;
    await fireEvent.click(button('Check for updates'));
    await push({ state: 'checking' });
    await push(available);
    pending.resolve(available);
    await settle();
    expect(subscribeAttempts).toBe(1);
  });

  it('a reply that settles before its frame is not state: the panel waits for the frame and never re-reads', async () => {
    const pending = deferred<UpdaterStatus>();
    const { button, live, push } = await mount(idle);
    replies.check_for_update = () => pending.promise;
    await fireEvent.click(button('Check for updates'));
    await push({ state: 'checking' });
    pending.resolve(available);
    await settle();
    expect(live()).toMatch(/checking for updates/i);
    expect(subscribeAttempts).toBe(1);
    await push(available);
    await waitFor(() => expect(live()).toContain('Version 0.2.0 is available'));
  });

  it('clears an old error when a frame changes the state, not while it stays the same', async () => {
    replies.download_update = () => Promise.reject({ code: 'stale', message: 'The available update changed. Check for updates again.' });
    const { button, section, push } = await mount(available);
    await fireEvent.click(button('Download update'));
    await waitFor(() => expect(section.getByRole('alert')).toBeTruthy());
    await settle();
    await push({ ...available });
    expect(section.queryByRole('alert')).not.toBeNull();
    await push(upToDate);
    expect(section.queryByRole('alert')).toBeNull();
  });

  it.each<[string, UpdaterStatus]>([
    ['error', { state: 'error', currentVersion: '0.1.0', code: 'failed', message: 'The update could not be completed.' }],
    ['readyToInstall', ready]
  ])('theme prompts work again after an accepted install falls back to %s', async (_name, next) => {
    const { view, button, live, push } = await mount(ready);
    await openSettingsPage(view, 'Appearance');
    await fireEvent.click(view.getByRole('button', { name: 'Create copy' }));
    await fireEvent.input(await view.findByRole('textbox', { name: 'Theme name' }), { target: { value: 'Unsaved name' } });
    await openSettingsPage(view, 'Updates & power');
    replies.install_update = () => rust({ state: 'installing', currentVersion: '0.1.0', version: '0.2.0' });
    await fireEvent.click(button('Install update'));
    await fireEvent.click(within(await view.findByRole('alertdialog')).getByRole('button', { name: 'Close and install' }));
    await waitFor(() => expect(live()).toMatch(/closing jasonshell/i));
    await settle();
    await push(next);
    await settle();
    await openSettingsPage(view, 'Appearance');
    await fireEvent.click(view.getByRole('combobox', { name: 'Theme' }));
    await fireEvent.click(view.getByRole('option', { name: /Base Light/, hidden: true }));
    expect((await view.findByRole('alertdialog')).textContent).toContain('Discard theme draft?');
  });
});
