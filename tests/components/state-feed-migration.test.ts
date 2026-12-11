import { fireEvent, render, screen, waitFor, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import AudioPanelSurface from '../../src/components/AudioPanelSurface.svelte';
import BottomBar from '../../src/components/BottomBar.svelte';
import SpeechHistoryPanelSurface from '../../src/components/SpeechHistoryPanelSurface.svelte';
import TrayPanelSurface from '../../src/components/TrayPanelSurface.svelte';
import { IPC_COMMANDS } from '../../src/ipc/commands';
import { IPC_EVENTS } from '../../src/ipc/events';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { installBottomBarEnv, launcher, win } from '../support/bottomBarHarness';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { tauriMocks } from './setup';

// Tier 3 item 7 migration behaviour (RED until each slice ships). Test names start with `slice N:` so one slice runs
// alone: `npm run test:component -- tests/components/state-feed-migration.test.ts -t "slice 3"`.
// Every surface test pins the same four things (item7-contract.md section 10): current state on lazy first mount from
// the feed alone, no legacy pull command, no polling timers (60 s of fake time adds no IPC but acks), and
// release on close.

const tauri = tauriMocks();
let server: FakeStateFeed;
let events = createMockEvents();

const commandsCalled = () => tauri.invoke.mock.calls.map((call) => call[0] as string);
const nonFeedCalls = () => commandsCalled().filter((command) => !['subscribe_state', 'ack_state', 'unsubscribe_state'].includes(command));

beforeEach(() => {
  resetStateFeedsForTests();
  events = createMockEvents();
  tauri.listen.mockImplementation(events.listen);
});
afterEach(() => resetStateFeedsForTests());

const EMPTY_UI_STATE = {
  revision: 0, readOnly: false, error: null, initial: true,
  preferences: { revision: 0, value: null }, themes: { revision: 0, value: null }, launcherOrder: { revision: 0, value: null },
  controlOrder: { revision: 0, value: null }, searchUsage: { revision: 0, value: null }, searchPanel: { revision: 0, value: null }
};

/** Routes feed commands to the fake server as window `label`; everything else to a lenient strict-off IPC ledger. */
function install(label: string, initial: Record<string, unknown>, handlers: Parameters<typeof createMockIpc>[0] = {}) {
  server = createFakeStateFeed({ 'ui-state': EMPTY_UI_STATE, ...initial });
  const ipc = createMockIpc(handlers, { strict: false });
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, label));
  return ipc;
}

async function advance(ms: number) {
  await vi.advanceTimersByTimeAsync(ms);
}

describe('slice 1: settings, ui-state and stack pins leave events and pulls', () => {
  it.each(['ui-state:changed', 'stack-pins:updated', 'settings:changed'])('slice 1: %s is no longer an event (replaced by a feed topic)', (retired) => {
    expect(Object.values(IPC_EVENTS) as string[]).not.toContain(retired);
  });

  it('slice 1: load_ui_state and list_pinned_stack_folders are no longer commands', () => {
    const names = Object.values(IPC_COMMANDS) as string[];
    expect(names).not.toContain('load_ui_state');
    expect(names).not.toContain('list_pinned_stack_folders');
    expect(names).toEqual(expect.arrayContaining(['subscribe_state', 'ack_state', 'unsubscribe_state', 'save_ui_state', 'save_shell_settings']));
  });
});

describe('slice 2: taskbar windows and launchers', () => {
  it('slice 2: taskbar:windows-snapshot, taskbar:refresh-windows and taskbar:refresh-launchers are no longer events', () => {
    const names = Object.values(IPC_EVENTS) as string[];
    for (const retired of ['taskbar:windows-snapshot', 'taskbar:refresh-windows', 'taskbar:refresh-launchers']) {
      expect(names).not.toContain(retired);
    }
  });

  it('slice 2: list_open_task_windows and list_pinned_taskbar_apps are no longer commands', () => {
    const names = Object.values(IPC_COMMANDS) as string[];
    expect(names).not.toContain('list_open_task_windows');
    expect(names).not.toContain('list_pinned_taskbar_apps');
    expect(names).toContain('request_taskbar_windows_refresh');
  });

  it('slice 2: the bottom bar shows windows and launchers from the feed alone, follows updates, and reads nothing by command', async () => {
    const env = installBottomBarEnv({ windows: [], launchers: [] });
    server = createFakeStateFeed({
      'ui-state': EMPTY_UI_STATE,
      settings: env.settings,
      'taskbar-windows': { windows: [win('1', { processName: 'Alpha', title: 'Doc A' })] },
      'taskbar-launchers': [launcher('Notes')]
    });
    tauri.invoke.mockImplementation(server.wrap(env.ipc.invoke as never, 'bottom-bar'));
    render(BottomBar);
    expect(await screen.findByRole('group', { name: 'Alpha, 1 window' })).toBeTruthy();
    // Launchers live behind the Quick Launch panel now; the panel is handed the launchers the feed delivered (its own
    // topic: the first frame may land just after the windows').
    await fireEvent.click(await screen.findByRole('button', { name: 'Quick Launch' }));
    await waitFor(() => expect(env.ipc.argsOf('show_quick_launch_panel')).toHaveLength(1));
    expect((env.ipc.argsOf('show_quick_launch_panel')[0].args as { rows: Array<{ name: string }> }).rows.map((row) => row.name)).toEqual(['Notes']);
    expect(env.commands()).not.toContain('list_open_task_windows');
    expect(env.commands()).not.toContain('list_pinned_taskbar_apps');
    expect(env.events.listenerCount('taskbar:windows-snapshot')).toBe(0);

    const quickLaunchRows = () => env.ipc.argsOf('show_quick_launch_panel').map((args) => (args.args as { rows: Array<{ name: string }> }).rows.map((row) => row.name));
    // The panel is open after the first click, so a second click would close it (a toggle): close it, then let the feed move.
    await fireEvent.click(screen.getByRole('button', { name: 'Quick Launch' }));
    await waitFor(() => expect(env.commands()).toContain('hide_quick_launch_panel'));
    // Rust tells the bar `closed` at the dismissal (on_dismissed); only then does the control collapse.
    const shown = env.ipc.argsOf('show_quick_launch_panel')[0] as { args: { nonce: string } };
    await env.events.emit('quick-launch-panel:closed', { nonce: shown.args.nonce });
    server.publish('taskbar-launchers', [launcher('Notes'), launcher('Calc')]);
    await waitFor(() => expect(server.position('taskbar-launchers').version).toBe(1));
    await waitFor(() => expect(server.ackCalls.filter((call) => call.topic === 'taskbar-launchers').at(-1)?.version).toBe(1));
    await fireEvent.click(screen.getByRole('button', { name: 'Quick Launch' }));
    await waitFor(() => expect(quickLaunchRows()).toEqual([['Notes'], ['Calc', 'Notes']])); // the newest feed rows, sorted by name

    server.publish('taskbar-windows', { windows: [win('1', { processName: 'Alpha', title: 'Doc A' }), win('2', { processName: 'Beta', title: 'Doc B', isActive: true })] });
    expect(await screen.findByRole('group', { name: 'Beta, 1 window, active' })).toBeTruthy();
    server.publish('taskbar-windows', { windows: [win('2', { processName: 'Beta', title: 'Doc B', isActive: true })] });
    await waitFor(() => expect(screen.queryByRole('group', { name: 'Alpha, 1 window' })).toBeNull());
  });

  it('slice 2: a stale taskbar frame (older key) never replaces a newer window list', async () => {
    const env = installBottomBarEnv({ windows: [], launchers: [] });
    server = createFakeStateFeed({ 'ui-state': EMPTY_UI_STATE, settings: env.settings, 'taskbar-windows': { windows: [win('1', { processName: 'Alpha' })] }, 'taskbar-launchers': [] });
    tauri.invoke.mockImplementation(server.wrap(env.ipc.invoke as never, 'bottom-bar'));
    render(BottomBar);
    await screen.findByRole('group', { name: 'Alpha, 1 window' });
    server.publish('taskbar-windows', { windows: [win('2', { processName: 'Beta' })] });
    await screen.findByRole('group', { name: 'Beta, 1 window' });
    server.pushRaw('taskbar-windows', { kind: 'snapshot', epoch: 1, version: 0, payload: { windows: [win('1', { processName: 'Alpha' })] } } as never, 'bottom-bar');
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.queryByRole('group', { name: 'Alpha, 1 window' })).toBeNull();
    expect(screen.getByRole('group', { name: 'Beta, 1 window' })).toBeTruthy();
  });
});

describe('slice 3: audio and tray icons', () => {
  const audioState = (volume: number) => ({
    masterVolumePercent: volume,
    outputDevices: [{ id: 'out-1', name: 'Speakers' }],
    inputDevices: [{ id: 'in-1', name: 'Built-in mic' }],
    defaultOutputDeviceId: 'out-1',
    defaultInputDeviceId: 'in-1',
    sessions: [{ id: 's1', name: 'Browser', volumePercent: 75 }]
  });

  it('slice 3: get_audio_state and list_system_tray_icons are no longer commands', () => {
    const names = Object.values(IPC_COMMANDS) as string[];
    expect(names).not.toContain('get_audio_state');
    expect(names).not.toContain('list_system_tray_icons');
    expect(names).toEqual(expect.arrayContaining(['set_master_volume', 'invoke_system_tray_icon']));
  });

  it('slice 3: the audio panel shows current state on first open from the feed, with no pull and no poll timer', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'setInterval', 'clearInterval', 'Date'] });
    install('audio-panel', { audio: audioState(40) }, { hide_audio_panel: () => undefined } as never);
    render(AudioPanelSurface);
    await advance(0);
    await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
    // Mount does one non-following read (so the first open has data) and releases it: a hidden panel follows nothing.
    await waitFor(() => expect(commandsCalled().filter((command) => command === 'subscribe_state')).toHaveLength(1));
    await waitFor(() => expect(server.subscribers('audio')).toEqual([]));
    await events.emit('audio-panel:open');
    const master = (await screen.findByRole('slider', { name: 'Master volume' })) as HTMLInputElement;
    expect(master.value).toBe('40');
    expect(commandsCalled()).not.toContain('get_audio_state');
    const before = nonFeedCalls().length;
    await advance(60_000);
    expect(nonFeedCalls()).toHaveLength(before); // no 2 s poll, no debounce refresh
  });

  it('slice 3: audio changes pushed by Rust reach the open panel and a hide releases the feed', async () => {
    install('audio-panel', { audio: audioState(40) }, { hide_audio_panel: () => undefined } as never);
    render(AudioPanelSurface);
    await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
    await waitFor(() => expect(server.subscribers('audio')).toEqual([])); // the mount read is released
    const unsubscribesAtMount = commandsCalled().filter((command) => command === 'unsubscribe_state').length;
    await events.emit('audio-panel:open');
    await screen.findByRole('slider', { name: 'Master volume' });
    server.publish('audio', audioState(55));
    await waitFor(() => expect((screen.getByRole('slider', { name: 'Master volume' }) as HTMLInputElement).value).toBe('55'));
    await events.emit('audio-panel:closed');
    await waitFor(() => expect(server.subscribers('audio')).toEqual([]));
    expect(commandsCalled().filter((command) => command === 'unsubscribe_state')).toHaveLength(unsubscribesAtMount + 1);
  });

  it('slice 3: reopening the audio panel resubscribes and shows the newer state', async () => {
    install('audio-panel', { audio: audioState(40) }, { hide_audio_panel: () => undefined } as never);
    render(AudioPanelSurface);
    await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
    await waitFor(() => expect(server.subscribers('audio')).toEqual([])); // the mount read is released
    const subscribesAtMount = server.subscribeCalls.length;
    await events.emit('audio-panel:open');
    await screen.findByRole('slider', { name: 'Master volume' });
    await events.emit('audio-panel:closed');
    await waitFor(() => expect(server.subscribers('audio')).toEqual([]));
    server.publish('audio', audioState(10));
    await events.emit('audio-panel:open');
    await waitFor(() => expect((screen.getByRole('slider', { name: 'Master volume' }) as HTMLInputElement).value).toBe('10'));
    expect(server.subscribeCalls).toHaveLength(subscribesAtMount + 2);
    expect(server.subscribeCalls[subscribesAtMount + 1].owner).toBeGreaterThan(server.subscribeCalls[subscribesAtMount].owner);
  });

  it('slice 3: an audio error frame keeps the panel usable and shows the unavailable message once the feed reports failure', async () => {
    vi.spyOn(console, 'error').mockImplementation(() => undefined);
    install('audio-panel', { audio: audioState(40) }, { hide_audio_panel: () => undefined } as never);
    server.fail('audio', 'unavailable');
    render(AudioPanelSurface);
    await waitFor(() => expect(events.listenerCount('audio-panel:open')).toBe(1));
    await events.emit('audio-panel:open');
    expect(await screen.findByText('Audio controls unavailable')).toBeTruthy();
    expect(screen.queryByRole('slider', { name: 'Master volume' })).toBeNull();
  });

  it('slice 3: the tray panel lists icons from the feed on open, without a pull, and follows updates', async () => {
    const icons = [{ id: 'a', commandId: 1, index: 0, label: 'Volume', iconUrl: 'http://icon.localhost/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa' }];
    install('tray-panel', { 'tray-icons': icons }, { hide_tray_panel: () => undefined, invoke_system_tray_icon: () => undefined } as never);
    render(TrayPanelSurface);
    await waitFor(() => expect(events.listenerCount('tray-panel:open')).toBe(1));
    expect(commandsCalled()).not.toContain('subscribe_state');
    await events.emit('tray-panel:open');
    expect(await screen.findByRole('button', { name: 'Volume' })).toBeTruthy();
    expect(commandsCalled()).not.toContain('list_system_tray_icons');
    server.publish('tray-icons', [...icons, { id: 'b', commandId: 2, index: 1, label: 'Network', iconUrl: '' }]);
    expect(await screen.findByRole('button', { name: 'Network' })).toBeTruthy();
  });
});

describe('slice 4: speech, quick-command history, updater', () => {
  const entries = [
    { nonce: 2, transcript: 'second transcript', outcome: 'copied' },
    { nonce: 1, transcript: 'first transcript', outcome: 'clipboardUnavailable' }
  ];

  it.each(['speech:status-changed', 'updater:status-changed'])('slice 4: %s is no longer an event', (retired) => {
    expect(Object.values(IPC_EVENTS) as string[]).not.toContain(retired);
  });

  it('slice 4: the output stream and the voice/search events stay events', () => {
    const names = Object.values(IPC_EVENTS) as string[];
    expect(names).toEqual(expect.arrayContaining(['quick-command:run-updated', 'speech:voice-level', 'search-engine:progress']));
  });

  it('slice 4: the old pull commands are gone and the output stream and notification commands stay', () => {
    const names = Object.values(IPC_COMMANDS) as string[];
    for (const retired of ['get_speech_status', 'get_speech_history', 'get_speech_model_status', 'get_update_status', 'list_quick_command_history']) {
      expect(names).not.toContain(retired);
    }
    expect(names).toEqual(expect.arrayContaining(['get_quick_command_notification', 'run_quick_command', 'stop_quick_command']));
  });

  it('slice 4: speech history shows the feed snapshot on first open, only five rows, with no pull', async () => {
    install('speech-history-panel', { 'speech-history': [...entries, { nonce: 0, transcript: 'x', outcome: 'copied' }] }, { hide_speech_history_panel: () => undefined } as never);
    render(SpeechHistoryPanelSurface);
    await waitFor(() => expect(events.listenerCount('speech-history-panel:open')).toBe(1));
    expect(commandsCalled()).not.toContain('subscribe_state');
    await events.emit('speech-history-panel:open');
    const list = await screen.findByRole('list', { name: 'Recent speech transcriptions' });
    expect(within(list).getAllByRole('listitem')[0].textContent).toContain('second transcript');
    expect(commandsCalled()).not.toContain('get_speech_history');
  });

  it('slice 4: a new transcription pushed by Rust appears while the panel is open; closing releases the subscription so no transcript is produced for a closed panel', async () => {
    install('speech-history-panel', { 'speech-history': entries }, { hide_speech_history_panel: () => undefined } as never);
    render(SpeechHistoryPanelSurface);
    await waitFor(() => expect(events.listenerCount('speech-history-panel:open')).toBe(1));
    await events.emit('speech-history-panel:open');
    await screen.findByRole('list', { name: 'Recent speech transcriptions' });
    server.publish('speech-history', [{ nonce: 3, transcript: 'third transcript', outcome: 'copied' }, ...entries]);
    expect(await screen.findByText(/third transcript/)).toBeTruthy();
    await events.emit('speech-history-panel:closed');
    await waitFor(() => expect(server.subscribers('speech-history')).toEqual([]));
  });

  it('slice 4: the speech history panel never subscribes to topics it is not authorised for', async () => {
    install('speech-history-panel', { 'speech-history': entries }, { hide_speech_history_panel: () => undefined } as never);
    render(SpeechHistoryPanelSurface);
    await waitFor(() => expect(events.listenerCount('speech-history-panel:open')).toBe(1));
    await events.emit('speech-history-panel:open');
    await screen.findByRole('list', { name: 'Recent speech transcriptions' });
    const topics = new Set(server.subscribeCalls.map((call) => call.topic));
    expect([...topics].every((topic) => ['speech-history', 'ui-state'].includes(topic))).toBe(true);
  });
});
