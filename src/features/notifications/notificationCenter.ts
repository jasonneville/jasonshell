/**
 * Renderer helpers for the notification center (PRD-32): strict parsing of the `notification-center` feed snapshot and the
 * plain-language labels the top bar bell and the flyout share. Notification text is untrusted app content: nothing here
 * interprets it as markup, and a surface must render it as text only.
 */

export type NotificationSource = 'windows' | 'jasonshell';
export type NotificationAccess = 'granted' | 'denied' | 'unavailable' | 'unknown';
export type FocusAssist = 'off' | 'quietHours' | 'busy' | 'presentation' | 'fullscreen' | 'unknown';

export interface NotificationEntry {
  id: string;
  source: NotificationSource;
  appName: string;
  title: string;
  body: string;
  arrivedAtMs: number;
  /** Icon store URL of the app's icon; '' means none (show the initial-letter fallback). */
  iconUrl: string;
}

export interface NotificationCenterSnapshot {
  access: NotificationAccess;
  entries: NotificationEntry[];
  unreadCount: number;
  doNotDisturb: boolean;
  focusAssist: FocusAssist;
}

export interface NotificationGroup {
  appName: string;
  entries: NotificationEntry[];
}

const SOURCES: readonly NotificationSource[] = ['windows', 'jasonshell'];
const ACCESS: readonly NotificationAccess[] = ['granted', 'denied', 'unavailable', 'unknown'];
const FOCUS: readonly FocusAssist[] = ['off', 'quietHours', 'busy', 'presentation', 'fullscreen', 'unknown'];

const UNKNOWN_APP = 'Unknown app';
const MAX_BADGE = 99;
const SECOND_MS = 1_000;
const MINUTE_MS = 60 * SECOND_MS;
const HOUR_MS = 60 * MINUTE_MS;
const DAY_MS = 24 * HOUR_MS;

const FOCUS_LABELS: Record<FocusAssist, string> = {
  off: 'Focus Assist is off',
  quietHours: 'Focus Assist: quiet hours',
  busy: 'Focus Assist: busy',
  presentation: 'Focus Assist: presentation mode',
  fullscreen: 'Focus Assist: full-screen app',
  unknown: 'Focus Assist: unknown'
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isCount(value: unknown): value is number {
  return typeof value === 'number' && Number.isInteger(value) && value >= 0;
}

function parseEntry(value: unknown): NotificationEntry | null {
  if (!isRecord(value)) return null;
  const { id, source, appName, title, body, arrivedAtMs, iconUrl } = value;
  if (typeof id !== 'string' || id.length === 0) return null;
  if (typeof source !== 'string' || !SOURCES.includes(source as NotificationSource)) return null;
  if (typeof appName !== 'string' || typeof title !== 'string' || typeof body !== 'string') return null;
  if (!isCount(arrivedAtMs)) return null;
  if (typeof iconUrl !== 'string') return null;
  return { id, source: source as NotificationSource, appName, title, body, arrivedAtMs, iconUrl };
}

/** Strict: any malformed field, a duplicate id or an unknown enum value rejects the whole frame. The result is a copy. */
export function parseNotificationCenterSnapshot(value: unknown): NotificationCenterSnapshot | null {
  if (!isRecord(value)) return null;
  const { access, entries, unreadCount, doNotDisturb, focusAssist } = value;
  if (typeof access !== 'string' || !ACCESS.includes(access as NotificationAccess)) return null;
  if (typeof focusAssist !== 'string' || !FOCUS.includes(focusAssist as FocusAssist)) return null;
  if (!Array.isArray(entries) || !isCount(unreadCount) || typeof doNotDisturb !== 'boolean') return null;
  const parsed: NotificationEntry[] = [];
  const seen = new Set<string>();
  for (const raw of entries) {
    const entry = parseEntry(raw);
    if (!entry || seen.has(entry.id)) return null;
    seen.add(entry.id);
    parsed.push(entry);
  }
  return {
    access: access as NotificationAccess,
    entries: parsed,
    unreadCount,
    doNotDisturb,
    focusAssist: focusAssist as FocusAssist
  };
}

/** The bell's accessible name: the unread count and Do Not Disturb are reported only when they apply. */
export function bellAriaLabel(snapshot: NotificationCenterSnapshot | null): string {
  const parts = ['Notifications'];
  if (snapshot && snapshot.unreadCount > 0) parts.push(`${snapshot.unreadCount} unread`);
  if (snapshot?.doNotDisturb) parts.push('do not disturb on');
  return parts.join(', ');
}

/** The badge text: empty for nothing unread, the count up to 99, then "99+". */
export function badgeText(unread: number): string {
  if (!Number.isFinite(unread) || unread <= 0) return '';
  return unread > MAX_BADGE ? `${MAX_BADGE}+` : String(Math.trunc(unread));
}

/** Groups by app in order of each app's newest entry (first appearance in the newest-first input); a blank name is "Unknown app". */
export function groupByApp(entries: readonly NotificationEntry[]): NotificationGroup[] {
  const groups = new Map<string, NotificationGroup>();
  for (const entry of entries) {
    const appName = entry.appName.trim() === '' ? UNKNOWN_APP : entry.appName;
    const group = groups.get(appName);
    if (group) group.entries.push(entry);
    else groups.set(appName, { appName, entries: [entry] });
  }
  return [...groups.values()];
}

/** "just now" for the first minute (and clock skew into the future), then "Nm ago", "Nh ago", "Nd ago". */
export function relativeTime(arrivedAtMs: number, nowMs: number): string {
  const elapsed = nowMs - arrivedAtMs;
  if (!(elapsed >= MINUTE_MS)) return 'just now';
  if (elapsed < HOUR_MS) return `${Math.floor(elapsed / MINUTE_MS)}m ago`;
  if (elapsed < DAY_MS) return `${Math.floor(elapsed / HOUR_MS)}h ago`;
  return `${Math.floor(elapsed / DAY_MS)}d ago`;
}

export function focusAssistLabel(focus: FocusAssist): string {
  return FOCUS_LABELS[focus] ?? FOCUS_LABELS.unknown;
}
