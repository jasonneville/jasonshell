import { describe, expect, it } from 'vitest';
import { defaultShellSettings } from '../../src/lib/settings';
import {
  badgeText,
  bellAriaLabel,
  focusAssistLabel,
  groupByApp,
  parseNotificationCenterSnapshot,
  relativeTime
} from '../../src/features/notifications/notificationCenter';

// PRD-32 renderer helpers. Required API in src/features/notifications/notificationCenter.ts:
//  * type NotificationEntry = { id; source: 'windows'|'jasonshell'; appName; title; body; arrivedAtMs: number; iconUrl: string }
//    (iconUrl is REQUIRED and strict: a string, '' meaning no icon; missing or non-string rejects the whole frame)
//  * type NotificationCenterSnapshot = { access: 'granted'|'denied'|'unavailable'|'unknown'; entries: NotificationEntry[];
//    unreadCount: number; doNotDisturb: boolean; focusAssist: 'off'|'quietHours'|'busy'|'presentation'|'fullscreen'|'unknown' }
//  * parseNotificationCenterSnapshot(value: unknown): NotificationCenterSnapshot | null   (strict; copies; never aliases)
//  * bellAriaLabel(s: NotificationCenterSnapshot | null): string
//      null / nothing unread and DND off -> "Notifications"; unread N>0 -> "Notifications, N unread";
//      DND on -> "Notifications, do not disturb on"; both -> "Notifications, N unread, do not disturb on"
//  * badgeText(unread: number): string   "" for 0 / negative / non-finite, "1".."99", "99+" above 99
//  * groupByApp(entries): { appName: string; entries: NotificationEntry[] }[]   groups ordered by their newest entry (i.e.
//    first appearance in the newest-first input), entries keep input order, blank appName -> "Unknown app"
//  * relativeTime(arrivedAtMs: number, nowMs: number): string   "just now" (<60s or future), "Nm ago", "Nh ago", "Nd ago"
//  * focusAssistLabel(f): string   off "Focus Assist is off"; quietHours "Focus Assist: quiet hours"; busy "Focus Assist: busy";
//      presentation "Focus Assist: presentation mode"; fullscreen "Focus Assist: full-screen app"; unknown "Focus Assist: unknown"
const entry = (over: Record<string, unknown> = {}) => ({
  id: 'win:App:1',
  source: 'windows',
  appName: 'Teams',
  title: 'Hello',
  body: 'World',
  arrivedAtMs: 1_000,
  iconUrl: 'http://icon.localhost/0123456789abcdef0123456789abcdef',
  ...over
});
const snap = (over: Record<string, unknown> = {}) => ({
  access: 'granted',
  entries: [entry()],
  unreadCount: 1,
  doNotDisturb: false,
  focusAssist: 'off',
  ...over
});

describe('parseNotificationCenterSnapshot', () => {
  it('accepts a well formed snapshot unchanged and never aliases the input', () => {
    const input = snap();
    const parsed = parseNotificationCenterSnapshot(input);
    expect(parsed).toEqual(snap());
    expect(parsed).not.toBe(input);
    expect(parsed!.entries[0]).not.toBe(input.entries[0]);
  });

  it('accepts an empty list for every access and focus state', () => {
    for (const access of ['granted', 'denied', 'unavailable', 'unknown']) {
      for (const focusAssist of ['off', 'quietHours', 'busy', 'presentation', 'fullscreen', 'unknown']) {
        expect(parseNotificationCenterSnapshot(snap({ access, focusAssist, entries: [], unreadCount: 0 }))).not.toBeNull();
      }
    }
  });

  it.each([
    ['null', null],
    ['undefined', undefined],
    ['a string', 'x'],
    ['an array', []],
    ['a number', 3]
  ])('rejects %s', (_name, value) => {
    expect(parseNotificationCenterSnapshot(value)).toBeNull();
  });

  it.each([
    ['unknown access value', { access: 'allowed' }],
    ['missing access', { access: undefined }],
    ['unknown focus value', { focusAssist: 'sleep' }],
    ['entries not an array', { entries: {} }],
    ['negative unread', { unreadCount: -1 }],
    ['fractional unread', { unreadCount: 1.5 }],
    ['string unread', { unreadCount: '1' }],
    ['NaN unread', { unreadCount: Number.NaN }],
    ['dnd not boolean', { doNotDisturb: 'yes' }]
  ])('rejects %s', (_name, over) => {
    expect(parseNotificationCenterSnapshot(snap(over))).toBeNull();
  });

  it.each([
    ['missing id', { id: undefined }],
    ['empty id', { id: '' }],
    ['numeric id', { id: 4 }],
    ['unknown source', { source: 'email' }],
    ['non-string title', { title: 3 }],
    ['non-string body', { body: null }],
    ['non-string appName', { appName: 1 }],
    ['negative time', { arrivedAtMs: -1 }],
    ['fractional time', { arrivedAtMs: 1.5 }],
    ['string time', { arrivedAtMs: '5' }]
  ])('rejects an entry with %s', (_name, over) => {
    expect(parseNotificationCenterSnapshot(snap({ entries: [entry(over)] }))).toBeNull();
  });

  it('rejects the whole frame when one entry is bad, and duplicate ids', () => {
    expect(parseNotificationCenterSnapshot(snap({ entries: [entry(), entry({ id: 'x', source: 'nope' })] }))).toBeNull();
    expect(parseNotificationCenterSnapshot(snap({ entries: [entry(), entry()] }))).toBeNull();
  });

  it('requires iconUrl on every entry: a string (empty means no icon) is kept verbatim', () => {
    const url = 'http://icon.localhost/0123456789abcdef0123456789abcdef';
    expect(parseNotificationCenterSnapshot(snap({ entries: [entry({ iconUrl: url })] }))!.entries[0].iconUrl).toBe(url);
    expect(parseNotificationCenterSnapshot(snap({ entries: [entry({ iconUrl: '' })] }))!.entries[0].iconUrl).toBe('');
  });

  it('rejects the whole frame when an entry iconUrl is missing or not a string', () => {
    for (const iconUrl of [undefined, null, 7, true, {}, ['x']]) {
      expect(parseNotificationCenterSnapshot(snap({ entries: [entry(), entry({ id: 'b', iconUrl })] })), String(iconUrl)).toBeNull();
    }
    const { iconUrl: _dropped, ...withoutIcon } = entry();
    expect(parseNotificationCenterSnapshot(snap({ entries: [withoutIcon] }))).toBeNull();
  });

  it('keeps hostile text as inert data (no markup interpretation here)', () => {
    const parsed = parseNotificationCenterSnapshot(snap({ entries: [entry({ title: '<img src=x onerror=alert(1)>', body: '</script>' })] }));
    expect(parsed!.entries[0].title).toBe('<img src=x onerror=alert(1)>');
  });
});

describe('bellAriaLabel', () => {
  const parsed = (over: Record<string, unknown>) => parseNotificationCenterSnapshot(snap(over));
  it('is the plain name without a snapshot or without anything to report', () => {
    expect(bellAriaLabel(null)).toBe('Notifications');
    expect(bellAriaLabel(parsed({ unreadCount: 0 }))).toBe('Notifications');
  });
  it('reports the unread count', () => {
    expect(bellAriaLabel(parsed({ unreadCount: 3 }))).toBe('Notifications, 3 unread');
    expect(bellAriaLabel(parsed({ unreadCount: 1 }))).toBe('Notifications, 1 unread');
  });
  it('reports Do Not Disturb, alone or with a count', () => {
    expect(bellAriaLabel(parsed({ unreadCount: 0, doNotDisturb: true }))).toBe('Notifications, do not disturb on');
    expect(bellAriaLabel(parsed({ unreadCount: 3, doNotDisturb: true }))).toBe('Notifications, 3 unread, do not disturb on');
  });
});

describe('badgeText', () => {
  it('is empty when there is nothing unread', () => {
    expect(badgeText(0)).toBe('');
    expect(badgeText(-4)).toBe('');
    expect(badgeText(Number.NaN)).toBe('');
    expect(badgeText(Number.POSITIVE_INFINITY)).toBe('');
  });
  it('shows the count up to 99 and caps above', () => {
    expect(badgeText(1)).toBe('1');
    expect(badgeText(42)).toBe('42');
    expect(badgeText(99)).toBe('99');
    expect(badgeText(100)).toBe('99+');
    expect(badgeText(5_000)).toBe('99+');
  });
});

describe('groupByApp', () => {
  const e = (id: string, appName: string, at: number) => entry({ id, appName, arrivedAtMs: at }) as ReturnType<typeof entry> & { source: 'windows' };
  it('returns no groups for no entries', () => {
    expect(groupByApp([])).toEqual([]);
  });
  it('groups by app, ordered by each app newest entry, keeping entry order', () => {
    const list = [e('1', 'Teams', 50), e('2', 'Mail', 40), e('3', 'Teams', 30), e('4', 'Mail', 20), e('5', 'Calendar', 10)] as never;
    const groups = groupByApp(list);
    expect(groups.map((g) => g.appName)).toEqual(['Teams', 'Mail', 'Calendar']);
    expect(groups[0].entries.map((x) => x.id)).toEqual(['1', '3']);
    expect(groups[1].entries.map((x) => x.id)).toEqual(['2', '4']);
    expect(groups[2].entries.map((x) => x.id)).toEqual(['5']);
  });
  it('merges a blank app name into one "Unknown app" group and never loses an entry', () => {
    const groups = groupByApp([e('1', '', 3), e('2', '   ', 2), e('3', 'Mail', 1)] as never);
    expect(groups.map((g) => g.appName)).toEqual(['Unknown app', 'Mail']);
    expect(groups.flatMap((g) => g.entries)).toHaveLength(3);
  });
  it('does not mutate its input', () => {
    const list = [e('1', 'A', 2), e('2', 'B', 1)] as never[];
    const copy = structuredClone(list);
    groupByApp(list as never);
    expect(list).toEqual(copy);
  });
});

describe('relativeTime', () => {
  const NOW = 10_000_000;
  it('is "just now" for the first minute and for clock skew into the future', () => {
    expect(relativeTime(NOW, NOW)).toBe('just now');
    expect(relativeTime(NOW - 59_000, NOW)).toBe('just now');
    expect(relativeTime(NOW + 5_000, NOW)).toBe('just now');
  });
  it('switches to minutes, hours and days at the boundaries', () => {
    expect(relativeTime(NOW - 60_000, NOW)).toBe('1m ago');
    expect(relativeTime(NOW - 59 * 60_000, NOW)).toBe('59m ago');
    expect(relativeTime(NOW - 60 * 60_000, NOW)).toBe('1h ago');
    expect(relativeTime(NOW - 23 * 3_600_000, NOW)).toBe('23h ago');
    expect(relativeTime(NOW - 24 * 3_600_000, NOW)).toBe('1d ago');
    expect(relativeTime(NOW - 3 * 24 * 3_600_000 - 5, NOW)).toBe('3d ago');
  });
});

describe('focusAssistLabel', () => {
  it('has one distinct plain-language label per state', () => {
    const labels = {
      off: 'Focus Assist is off',
      quietHours: 'Focus Assist: quiet hours',
      busy: 'Focus Assist: busy',
      presentation: 'Focus Assist: presentation mode',
      fullscreen: 'Focus Assist: full-screen app',
      unknown: 'Focus Assist: unknown'
    } as const;
    for (const [state, label] of Object.entries(labels)) expect(focusAssistLabel(state as never)).toBe(label);
    expect(new Set(Object.values(labels)).size).toBe(6);
  });
});

describe('notification settings defaults (shell setting, Rust-owned)', () => {
  it('Do Not Disturb is off and Focus Assist is followed by default', () => {
    expect((defaultShellSettings() as unknown as { notifications: unknown }).notifications).toEqual({
      doNotDisturb: false,
      followFocusAssist: true
    });
  });
});
