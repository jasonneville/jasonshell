import '../../../src/app.css';
import { emit } from '@tauri-apps/api/event';
import { mount } from 'svelte';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import NotificationCenterSurface from '../../../src/components/NotificationCenterSurface.svelte';
import { uiState } from '../../../src/lib/uiState';
import { createBridgeFeed, NOT_HANDLED } from '../support/bridgeFeed';

// PRD-32 journey: the PRODUCTION NotificationCenterSurface behind the real @tauri-apps/api transport, as window
// `notification-center`. Mocked: the `notification-center` feed (frames are produced here exactly like Rust would after each
// command: dismiss/clear/mark-read/DND each republish the snapshot) and every command (recorded in `fixture.ledger`).
// `?access=denied|unavailable`, `?dnd=1`, `?focus=quietHours`, `?empty=1`, `?failDismiss=1`, `?failActivate=1` seed the first frame;
// `?noIcons=1` sends every entry with `iconUrl: ''`; `?unread=N` makes the newest N entries unread (default: all).
// Icon URLs are `http://icon.localhost/<32 hex>`; the spec harness routes them to a placeholder image (context.route).
// Real: layout, focus, clicks, keyboard and the production stylesheets.
const params = new URLSearchParams(location.search);
document.documentElement.dataset.theme = params.get('theme') ?? 'base-dark';

type Entry = { id: string; source: 'windows' | 'jasonshell'; appName: string; title: string; body: string; arrivedAtMs: number; iconUrl: string };
const icon = (hex: string) => (params.get('noIcons') === '1' ? '' : `http://icon.localhost/${hex.repeat(32)}`);
const now = Date.now();
const entries: Entry[] = params.get('empty') === '1' ? [] : [
  { id: 'win:Teams:2', source: 'windows', appName: 'Teams', title: 'Lunch?', body: 'Anyone around', arrivedAtMs: now - 6 * 60_000, iconUrl: icon('a') },
  { id: 'win:Teams:1', source: 'windows', appName: 'Teams', title: 'Standup moved', body: 'Now at 10:30', arrivedAtMs: now - 20 * 60_000, iconUrl: icon('a') },
  { id: 'js:1', source: 'jasonshell', appName: 'JasonShell', title: 'build finished', body: '', arrivedAtMs: now - 2 * 3_600_000, iconUrl: icon('b') }
];
const state = {
  access: params.get('access') ?? 'granted',
  doNotDisturb: params.get('dnd') === '1',
  focusAssist: params.get('focus') ?? 'off',
  readAt: 0
};
// `?unread=N`: only the newest N seeded entries start unread (older ones count as already read).
const seededUnread = params.get('unread');
if (seededUnread !== null) state.readAt = entries[Number(seededUnread)]?.arrivedAtMs ?? 0;
const unread = () => entries.filter((entry) => entry.arrivedAtMs > state.readAt).length;
const snapshot = () => ({
  access: state.access, entries: structuredClone(entries), unreadCount: unread(), doNotDisturb: state.doNotDisturb, focusAssist: state.focusAssist
});

const { feed, handle } = createBridgeFeed('notification-center', { 'notification-center': snapshot() }, {});
const republish = () => feed.publish('notification-center', snapshot());

const ledger: Array<{ command: string; args: unknown }> = [];
mockWindows('notification-center');
mockIPC((command, args) => {
  const payload = (args ?? {}) as Record<string, any>;
  if (!['subscribe_state', 'ack_state', 'unsubscribe_state'].includes(command)) ledger.push({ command, args: structuredClone(payload) });
  const handled = handle(command, payload);
  if (handled !== NOT_HANDLED) return handled;
  switch (command) {
    case 'dismiss_notification': {
      if (params.get('failDismiss') === '1') throw { code: 'notFound', message: 'gone' };
      const at = entries.findIndex((entry) => entry.id === payload.id);
      if (at < 0) throw { code: 'notFound', message: 'unknown id' };
      entries.splice(at, 1);
      republish();
      return undefined;
    }
    case 'activate_notification': {
      // Rust: authorize, open the source, remove the entry and republish; the flyout hide is Rust's too (not recorded here).
      if (params.get('failActivate') === '1') throw { code: 'notFound', message: 'gone' };
      const at = entries.findIndex((entry) => entry.id === payload.id);
      if (at < 0) throw { code: 'notFound', message: 'unknown id' };
      entries.splice(at, 1);
      republish();
      return undefined;
    }
    case 'clear_notifications': entries.length = 0; republish(); return undefined;
    case 'mark_notifications_read': state.readAt = Date.now() + 1; republish(); return undefined;
    case 'set_do_not_disturb': state.doNotDisturb = Boolean(payload.enabled); republish(); return undefined;
    default: return undefined;
  }
}, { shouldMockEvents: true });

uiState().start();

const host = window as unknown as Record<string, unknown>;
host.fixture = {
  ledger,
  calls: (command: string) => ledger.filter((entry) => entry.command === command),
  /** Rust: a toast arrived (Windows poller or a Quick Command completion). */
  arrive: (entry: Partial<Entry> & { id: string }) => {
    entries.unshift({ source: 'windows', appName: 'Mail', title: 'New mail', body: '', arrivedAtMs: Date.now() + 1_000, iconUrl: icon('c'), ...entry });
    republish();
  },
  /** Rust: the toast was removed outside the app (reconcile). */
  remove: (id: string) => { const at = entries.findIndex((entry) => entry.id === id); if (at >= 0) entries.splice(at, 1); republish(); },
  setFocus: (focus: string) => { state.focusAssist = focus; republish(); },
  /** Mirrors Rust showing the window: the open event starts the feed. */
  open: () => emit('notification-center:open'),
  subscribers: () => feed.subscribers('notification-center').length,
  entryCount: () => entries.length
};

mount(NotificationCenterSurface, { target: document.querySelector<HTMLElement>('#surface')! });
await new Promise((resolve) => setTimeout(resolve, 50));
await emit('notification-center:open');
document.documentElement.dataset.ready = 'true';
