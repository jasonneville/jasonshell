import { render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { resetStateFeedsForTests } from '../../src/lib/stateFeed.svelte';
import { createFakeStateFeed, type FakeStateFeed } from '../support/mockStateFeed';
import { createMockEvents, createMockIpc } from '../support/mockIpc';
import { tauriMocks } from './setup';
import AudioPanelSurface from '../../src/components/AudioPanelSurface.svelte';
import CalendarPanelSurface from '../../src/components/CalendarPanelSurface.svelte';
import NotificationCenterSurface from '../../src/components/NotificationCenterSurface.svelte';
import SpeechHistoryPanelSurface from '../../src/components/SpeechHistoryPanelSurface.svelte';
import TrayPanelSurface from '../../src/components/TrayPanelSurface.svelte';

// DISMISS-05 (fix #3, contract item 5). Every transient flyout closes on Escape with the same rules (shared
// `handlePanelEscape(event, close)` in src/lib/panelEscape.ts):
//  * an Escape that an inner layer already consumed (`defaultPrevented`) never closes the panel;
//  * a held key (`repeat`) never closes the panel and is swallowed (preventDefault), so a stray repeat cannot hit a
//    freshly opened panel;
//  * a plain Escape is preventDefault'ed and closes the panel exactly once.
// Escape is dispatched from inside the dialog and bubbles, so window- and dialog-level handlers are both exercised.
// Island has its own layered handler: tests/components/island-panel-surface.test.ts and the source contract in
// tests/overlayDismissalWiring.test.mjs cover it.
type Surface = {
  id: string;
  component: unknown;
  dialog: string;
  hide: string;
  openEvent: string | null;
  topics: Record<string, unknown>;
  label: string;
};

const audioState = {
  masterVolumePercent: 40,
  outputDevices: [{ id: 'out-1', name: 'Speakers' }],
  inputDevices: [{ id: 'in-1', name: 'Built-in mic' }],
  defaultOutputDeviceId: 'out-1',
  defaultInputDeviceId: 'in-1',
  sessions: [{ id: 's1', name: 'Browser', volumePercent: 75 }]
};
const notifications = {
  access: 'granted',
  entries: [{ id: 'win:Teams:1', source: 'windows', appName: 'Teams', title: 'Standup moved', body: 'Now', arrivedAtMs: Date.now(), iconUrl: '' }],
  unreadCount: 1,
  doNotDisturb: false,
  focusAssist: 'off'
};

const SURFACES: Surface[] = [
  { id: 'audio', component: AudioPanelSurface, dialog: 'Sound controls', hide: 'hide_audio_panel', openEvent: 'audio-panel:open', topics: { audio: audioState }, label: 'audio-panel' },
  { id: 'calendar', component: CalendarPanelSurface, dialog: 'Calendar and time', hide: 'hide_calendar_panel', openEvent: null, topics: {}, label: 'calendar-panel' },
  { id: 'tray', component: TrayPanelSurface, dialog: 'Notification area icons', hide: 'hide_tray_panel', openEvent: 'tray-panel:open', topics: { 'tray-icons': [] }, label: 'tray-panel' },
  { id: 'speech history', component: SpeechHistoryPanelSurface, dialog: 'Speech history', hide: 'hide_speech_history_panel', openEvent: 'speech-history-panel:open', topics: { 'speech-history': [] }, label: 'speech-history-panel' },
  { id: 'notification center', component: NotificationCenterSurface, dialog: 'Notifications', hide: 'hide_notification_center', openEvent: 'notification-center:open', topics: { 'notification-center': notifications }, label: 'notification-center' }
];

let ipc = createMockIpc();
let events = createMockEvents();
let server: FakeStateFeed;

beforeEach(() => {
  resetStateFeedsForTests();
  ipc = createMockIpc({}, { strict: false });
  events = createMockEvents();
});
afterEach(() => resetStateFeedsForTests());

const settle = (ms = 40) => new Promise((resolve) => setTimeout(resolve, ms));
const hides = (surface: Surface) => ipc.callsOf(surface.hide as never).length;

async function mount(surface: Surface) {
  server = createFakeStateFeed(surface.topics as never);
  const tauri = tauriMocks();
  tauri.invoke.mockImplementation(server.wrap(ipc.invoke as never, surface.label));
  tauri.listen.mockImplementation(events.listen);
  render(surface.component as never);
  if (surface.openEvent) {
    await waitFor(() => expect(events.listenerCount(surface.openEvent!)).toBe(1));
    await events.emit(surface.openEvent);
  }
  await settle();
  const dialog = screen.getByRole('dialog', { name: surface.dialog });
  // A control inside the dialog: the realistic keydown target (focus is on a control, not on the dialog itself).
  const inner = (dialog.querySelector('button') ?? dialog) as HTMLElement;
  return { dialog, inner };
}

const escape = (init: KeyboardEventInit = {}) => new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true, ...init });

describe.each(SURFACES)('Escape on the $id flyout', (surface) => {
  it('closes once and prevents the default action', async () => {
    const { inner } = await mount(surface);
    const event = escape();
    inner.dispatchEvent(event);
    await waitFor(() => expect(hides(surface)).toBe(1));
    expect(event.defaultPrevented, 'Escape is consumed by the panel').toBe(true);
    await settle();
    expect(hides(surface)).toBe(1);
  });

  it('ignores a held (repeat) Escape: no close, and the repeat is swallowed', async () => {
    const { inner } = await mount(surface);
    const event = escape({ repeat: true });
    inner.dispatchEvent(event);
    await settle(60);
    expect(hides(surface), 'a repeat must never close the panel').toBe(0);
    expect(event.defaultPrevented, 'a repeat is swallowed').toBe(true);
  });

  it('skips an Escape an inner layer already handled (defaultPrevented)', async () => {
    const { inner } = await mount(surface);
    inner.addEventListener('keydown', (event) => { if (event.key === 'Escape') event.preventDefault(); });
    inner.dispatchEvent(escape());
    await settle(60);
    expect(hides(surface), 'inner layer consumed Escape: the panel stays open').toBe(0);
  });

  it('does not react to other keys', async () => {
    const { inner } = await mount(surface);
    inner.dispatchEvent(new KeyboardEvent('keydown', { key: 'a', bubbles: true, cancelable: true }));
    inner.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    await settle(40);
    expect(hides(surface)).toBe(0);
  });
});
