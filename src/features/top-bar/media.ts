// Pure helpers for the top-bar now-playing widget (PRD-33): strict parsing of the `media` feed payload and the
// text / accessible-label formatters. No DOM, no feed access: the widget owns those.
import type { ArtPalette, MediaSession, MediaSnapshot, MediaStatus, MediaVolume } from '../../ipc/bindings.js';
import { sanitizeIconUrl } from '../../ipc/iconUrl.js';

export type { ArtPalette, MediaSession, MediaSnapshot, MediaStatus, MediaVolume };

const STATUSES: readonly string[] = ['playing', 'paused', 'stopped', 'changing', 'closed', 'opened', 'unknown'];

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

const HEX_COLOUR = /^#[0-9a-f]{6}$/iu;

/** The art palette, lowercased, only when both colours are `#rrggbb`; anything else is `null` (the panel derives one). */
function parsePalette(value: unknown): ArtPalette | null {
  if (!isRecord(value)) return null;
  const { dominant, secondary } = value;
  if (typeof dominant !== 'string' || typeof secondary !== 'string') return null;
  if (!HEX_COLOUR.test(dominant) || !HEX_COLOUR.test(secondary)) return null;
  return { dominant: dominant.toLowerCase(), secondary: secondary.toLowerCase() };
}

/** A finite, non-negative number or `null` (timeline fields are decoration for the scrubber and never reject a session). */
function parseMs(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : null;
}

/** `{ percent: 0..100 integer, muted }` only when both are valid; anything else is `null` (no volume row). */
function parseVolume(value: unknown): MediaVolume | null {
  if (!isRecord(value)) return null;
  const { percent, muted } = value;
  if (typeof percent !== 'number' || !Number.isFinite(percent) || typeof muted !== 'boolean') return null;
  return { percent: Math.min(100, Math.max(0, Math.round(percent))), muted };
}

function parseSession(value: unknown): MediaSession | undefined {
  if (!isRecord(value)) return undefined;
  const { appName, title, artist, album, status, canPlayPause, canNext, canPrevious } = value;
  if (typeof appName !== 'string' || typeof title !== 'string' || typeof artist !== 'string') return undefined;
  if (album !== null && typeof album !== 'string') return undefined;
  if (typeof status !== 'string' || !STATUSES.includes(status)) return undefined;
  if (typeof canPlayPause !== 'boolean' || typeof canNext !== 'boolean' || typeof canPrevious !== 'boolean') return undefined;
  // Icon, art and palette are decoration: a missing (pre-D1 payload) or invalid value degrades to the empty form and never
  // rejects the session. URLs survive only in the exact icon-protocol shape, so nothing else ever reaches an `src`.
  // Timeline and volume degrade the same way (missing or invalid -> null / false). Without a duration there is no
  // position and no seeking, whatever else was sent.
  const durationMs = parseMs(value.durationMs);
  const positionMs = durationMs === null ? null : parseMs(value.positionMs);
  const positionUpdatedAtMs = positionMs === null ? null : parseMs(value.positionUpdatedAtMs);
  return {
    appName,
    appIconUrl: sanitizeIconUrl(value.appIconUrl),
    artUrl: sanitizeIconUrl(value.artUrl),
    artPalette: parsePalette(value.artPalette),
    title,
    artist,
    album,
    status: status as MediaStatus,
    canPlayPause,
    canNext,
    canPrevious,
    positionMs: positionMs === null || durationMs === null ? null : Math.min(positionMs, durationMs),
    durationMs,
    positionUpdatedAtMs,
    canSeek: value.canSeek === true && durationMs !== null,
    // Live means "no range"; a known duration contradicts it.
    isLive: value.isLive === true && durationMs === null,
    volume: parseVolume(value.volume)
  };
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
