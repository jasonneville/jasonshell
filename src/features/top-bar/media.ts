// Pure helpers for the top-bar now-playing widget (PRD-33): strict parsing of the `media` feed payload and the
// text / accessible-label formatters. No DOM, no feed access: the widget owns those.
import type { MediaSession, MediaSnapshot, MediaStatus } from '../../ipc/bindings.js';

export type { MediaSession, MediaSnapshot, MediaStatus };

const STATUSES: readonly string[] = ['playing', 'paused', 'stopped', 'changing', 'closed', 'opened', 'unknown'];

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

function parseSession(value: unknown): MediaSession | undefined {
  if (!isRecord(value)) return undefined;
  const { appName, title, artist, album, status, canPlayPause, canNext, canPrevious } = value;
  if (typeof appName !== 'string' || typeof title !== 'string' || typeof artist !== 'string') return undefined;
  if (album !== null && typeof album !== 'string') return undefined;
  if (typeof status !== 'string' || !STATUSES.includes(status)) return undefined;
  if (typeof canPlayPause !== 'boolean' || typeof canNext !== 'boolean' || typeof canPrevious !== 'boolean') return undefined;
  return { appName, title, artist, album, status: status as MediaStatus, canPlayPause, canNext, canPrevious };
}

/** The `media` payload, copied; `null` on any malformed value (a null `session` is valid: nothing is playing). */
export function parseMediaSnapshot(value: unknown): MediaSnapshot | null {
  if (!isRecord(value) || !('session' in value)) return null;
  if (value.session === null) return { session: null };
  const session = parseSession(value.session);
  return session ? { session } : null;
}

/** "Title — Artist", else the title, else the app name. */
export function mediaLabel(session: MediaSession): string {
  const title = session.title.trim();
  const artist = session.artist.trim();
  if (!title) return session.appName;
  return artist ? `${title} — ${artist}` : title;
}

/** "Now playing: Title by Artist in App" (the artist and title parts drop out when empty). */
export function mediaAriaLabel(session: MediaSession): string {
  const title = session.title.trim();
  const artist = session.artist.trim();
  const track = title ? (artist ? `${title} by ${artist}` : title) : '';
  return track ? `Now playing: ${track} in ${session.appName}` : `Now playing: ${session.appName}`;
}

export function playPauseLabel(status: MediaStatus): 'Pause' | 'Play' {
  return status === 'playing' ? 'Pause' : 'Play';
}
