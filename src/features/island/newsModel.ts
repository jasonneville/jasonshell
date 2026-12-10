import type { NewsCluster as WireNewsCluster, NewsFeed as WireNewsFeed, NewsOutlet as WireNewsOutlet, NewsStory as WireNewsStory, NewsTopic as WireNewsTopic } from '../../ipc/bindings.js';

/**
 * Pure model of the island News tab: topic ids, the saved `news` section shape, the feed wire types and the strict
 * parse of the saved state. No DOM, no IPC, no clock reads: callers pass the time in.
 *
 * `parseNewsState` REJECTS (returns `null`), it never clamps or repairs: it mirrors the Rust `validate_news` rules in
 * docs/plans/island-news-tab.md section 7. Use `newsStateOrDefault` when a usable state is needed.
 */

/**
 * The fixed topics, in pill order. This is the wire `NewsTopic` of `src/ipc/bindings.ts`: `local` is a flag on a story
 * or cluster, never a topic, and the saved state may not name it (Rust `validate_news`).
 */
export const NEWS_TOPICS = ['tech', 'science', 'space', 'world', 'business', 'climate', 'health', 'sports'] as const satisfies readonly WireNewsTopic[];
export type NewsTopic = WireNewsTopic;
/** Alias kept for callers: every topic id a story can carry or the saved state can name (no `local`). */
export const NEWS_TOPIC_IDS = NEWS_TOPICS;
export type NewsTopicId = NewsTopic;

export const NEWS_TOPIC_LABELS: Readonly<Record<NewsTopic, string>> = {
  tech: 'Tech',
  science: 'Science',
  space: 'Space',
  world: 'World',
  business: 'Business',
  climate: 'Climate',
  health: 'Health',
  sports: 'Sports'
};

/** The label of the Local pill and section (a flag, not a topic). */
export const NEWS_LOCAL_LABEL = 'Local';

export const isNewsTopicId = (value: unknown): value is NewsTopic =>
  typeof value === 'string' && (NEWS_TOPICS as readonly string[]).includes(value);

export function topicLabel(topic: string): string {
  return isNewsTopicId(topic) ? NEWS_TOPIC_LABELS[topic] : '';
}

// ------------------------------------------------------------------------------------------------ outlets

/**
 * An outlet id predicate. The allowlist lives in Rust (`src-tauri/src/news/outlets.rs`); the renderer learns the real
 * ids from the feed, so callers build a validator from feed data with `outletValidator`. Until then `isOutletIdShape`
 * only checks the shape (lowercase letters, digits, `-`, `_`; 1 to 32 characters).
 */
export type OutletIdCheck = (id: string) => boolean;

export const isOutletIdShape: OutletIdCheck = (id) => typeof id === 'string' && /^[a-z0-9][a-z0-9_-]{0,31}$/.test(id);

/** A validator for exactly the given outlet ids (for example the `outletId`s seen in the feed). */
export function outletValidator(ids: Iterable<string>): OutletIdCheck {
  const known = new Set(ids);
  return (id) => known.has(id);
}

// ------------------------------------------------------------------------------------------------ wire types

/** The wire types are the generated ones; nothing is re-declared here. */
export type NewsStory = WireNewsStory;
export type NewsCluster = WireNewsCluster;
export type NewsFeed = WireNewsFeed;
export type NewsOutlet = WireNewsOutlet;

/** The story's publish time in epoch ms; a story without one counts as ancient (ranks last, reads "just now"-safe). */
export const storyMs = (story: Pick<WireNewsStory, 'publishedMs'>): number => story.publishedMs ?? 0;

// ------------------------------------------------------------------------------------------------ saved state

export interface NewsWeight {
  /** Learned weight in [-1, 1] as of `at`. */
  w: number;
  /** Epoch ms of the last write. */
  at: number;
}

export interface NewsDismissal {
  topic: NewsTopic;
  at: number;
}

export interface NewsReadEntry {
  id: string;
  at: number;
}

export const READER_SIZES = ['s', 'm', 'l', 'xl'] as const;
export const READER_WIDTHS = ['narrow', 'normal', 'wide'] as const;
export type ReaderSize = (typeof READER_SIZES)[number];
export type ReaderWidth = (typeof READER_WIDTHS)[number];

/**
 * A user-added outlet as saved in the `news` section (P3-B). Rust is its only writer (`news_add_outlet`,
 * `news_remove_outlet`); the renderer reads it for the Following list and the remove-undo, and `save_news_state` ignores
 * whatever list it sends. `id` is `u` + 8 hex of sha256(feedUrl); `feedUrl` is the normalised https address.
 */
export interface NewsCustomOutlet {
  id: string;
  name: string;
  feedUrl: string;
}

export interface NewsState {
  version: 1;
  learning: boolean;
  topics: Record<string, NewsWeight>;
  outlets: Record<string, NewsWeight>;
  followed: NewsTopic[];
  muted: NewsTopic[];
  hiddenOutlets: string[];
  dismissed: NewsDismissal[];
  read: NewsReadEntry[];
  reader: { size: ReaderSize; width: ReaderWidth };
  /** At most 5 user-added outlets (absent in sections written before P3-B, which read as empty). */
  customOutlets: NewsCustomOutlet[];
}

export const MAX_CUSTOM_OUTLETS = 5;
export const MAX_CUSTOM_URL_CHARS = 512;
export const MAX_CUSTOM_NAME_CHARS = 40;
export const MAX_NEWS_TOPICS = 16;
export const MAX_NEWS_OUTLETS = 32;
export const MAX_NEWS_DISMISSED = 16;
export const MAX_NEWS_READ = 200;
export const MAX_NEWS_STATE_BYTES = 16 * 1024;
export const NEWS_READ_TTL_MS = 72 * 3_600_000;
const DAY_MS = 86_400_000;

export const DEFAULT_NEWS_STATE: NewsState = Object.freeze({
  version: 1,
  learning: true,
  topics: Object.freeze({}) as Record<string, NewsWeight>,
  outlets: Object.freeze({}) as Record<string, NewsWeight>,
  followed: Object.freeze([]) as unknown as NewsTopic[],
  muted: Object.freeze([]) as unknown as NewsTopic[],
  hiddenOutlets: Object.freeze([]) as unknown as string[],
  dismissed: Object.freeze([]) as unknown as NewsDismissal[],
  read: Object.freeze([]) as unknown as NewsReadEntry[],
  reader: Object.freeze({ size: 'm', width: 'normal' }) as NewsState['reader'],
  customOutlets: Object.freeze([]) as unknown as NewsCustomOutlet[]
}) as NewsState;

/** A fresh, mutable-safe default (never the frozen shared value). */
export function freshNewsState(): NewsState {
  return {
    version: 1,
    learning: true,
    topics: {},
    outlets: {},
    followed: [],
    muted: [],
    hiddenOutlets: [],
    dismissed: [],
    read: [],
    reader: { size: 'm', width: 'normal' },
    customOutlets: []
  };
}

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === 'object' && value !== null && !Array.isArray(value);

const hasOnly = (value: Record<string, unknown>, keys: readonly string[]) => Object.keys(value).every((key) => keys.includes(key));

const validAt = (value: unknown, nowMs: number): value is number =>
  typeof value === 'number' && Number.isInteger(value) && value >= 0 && value <= nowMs + DAY_MS;

function parseWeights(value: unknown, validKey: (key: string) => boolean, cap: number, nowMs: number): Record<string, NewsWeight> | null {
  if (!isObject(value)) return null;
  const keys = Object.keys(value);
  if (keys.length > cap) return null;
  const out: Record<string, NewsWeight> = {};
  for (const key of keys) {
    if (!validKey(key)) return null;
    const entry = value[key];
    if (!isObject(entry) || !hasOnly(entry, ['w', 'at'])) return null;
    const { w, at } = entry;
    if (typeof w !== 'number' || !Number.isFinite(w) || w < -1 || w > 1) return null;
    if (!validAt(at, nowMs)) return null;
    out[key] = { w, at };
  }
  return out;
}

function parseIdList(value: unknown, valid: (id: string) => boolean, cap: number): string[] | null {
  if (!Array.isArray(value) || value.length > cap) return null;
  const seen = new Set<string>();
  for (const id of value) {
    if (typeof id !== 'string' || !valid(id) || seen.has(id)) return null;
    seen.add(id);
  }
  return [...value] as string[];
}

const CUSTOM_ID = /^u[0-9a-f]{8}$/;
const BLOCKED_SUFFIXES = ['localhost', 'local', 'internal', 'localdomain', 'lan', 'home.arpa', 'arpa'];
const codePoints = (text: string) => [...text].length;
const hasControl = (text: string) => /[\u0000-\u001f\u007f-\u009f]/.test(text);

/**
 * Whether `value` is an https feed address of the shape Rust stores: https, no user info, no port, a DNS name (not an
 * IP literal, not `localhost` or a private-network suffix), at most 512 characters, no fragment, no whitespace. Rust also
 * requires the stored text to equal its own normalisation and the id to equal the hash of it; the renderer only re-checks
 * the shape (Rust validated the section).
 */
export function isCustomFeedUrl(value: unknown): value is string {
  if (typeof value !== 'string' || value.length === 0 || codePoints(value) > MAX_CUSTOM_URL_CHARS) return false;
  if (!/^https:\/\//i.test(value) || /[\s\\#]/.test(value) || hasControl(value)) return false;
  let url: URL;
  try {
    url = new URL(value);
  } catch {
    return false;
  }
  const host = url.hostname;
  if (url.protocol !== 'https:' || url.username !== '' || url.password !== '' || url.port !== '') return false;
  if (host === '' || host.startsWith('[') || host.endsWith('.') || !host.includes('.')) return false;
  if (!/^[a-z0-9.-]+$/i.test(host) || /^\d+$/.test(host.slice(host.lastIndexOf('.') + 1))) return false;
  const lower = host.toLowerCase();
  return !BLOCKED_SUFFIXES.some((suffix) => lower === suffix || lower.endsWith(`.${suffix}`));
}

function parseCustomOutlets(value: unknown): NewsCustomOutlet[] | null {
  if (value === undefined) return [];
  if (!Array.isArray(value) || value.length > MAX_CUSTOM_OUTLETS) return null;
  const ids = new Set<string>();
  const urls = new Set<string>();
  const out: NewsCustomOutlet[] = [];
  for (const entry of value) {
    if (!isObject(entry) || Object.keys(entry).length !== 3 || !hasOnly(entry, ['id', 'name', 'feedUrl'])) return null;
    const { id, name, feedUrl } = entry;
    if (typeof id !== 'string' || !CUSTOM_ID.test(id) || ids.has(id)) return null;
    if (typeof name !== 'string' || name === '' || name.trim() !== name || codePoints(name) > MAX_CUSTOM_NAME_CHARS || hasControl(name)) return null;
    if (!isCustomFeedUrl(feedUrl) || urls.has(feedUrl)) return null;
    ids.add(id);
    urls.add(feedUrl);
    out.push({ id, name, feedUrl });
  }
  return out;
}

/**
 * The strict parse of a saved `news` section, or `null` when ANY rule is broken: wrong version, an unknown key at any
 * level, a non-finite or out-of-range weight, a bad `at`, a duplicate, an unknown topic or outlet id, a list over its
 * cap, a bad read id, or a serialized size over 16 KiB. Never mutates its input, never clamps.
 *
 * @param isOutletId the Rust allowlist as a predicate (see `outletValidator`); defaults to a shape check.
 * @param nowMs the clock for the "not more than 1 day in the future" rule; defaults to `Date.now()`.
 */
export function parseNewsState(value: unknown, isOutletId: OutletIdCheck = isOutletIdShape, nowMs: number = Date.now()): NewsState | null {
  if (!isObject(value)) return null;
  if (!hasOnly(value, ['version', 'learning', 'topics', 'outlets', 'followed', 'muted', 'hiddenOutlets', 'dismissed', 'read', 'reader', 'customOutlets'])) return null;
  if (value.version !== 1 || typeof value.learning !== 'boolean') return null;

  const customOutlets = parseCustomOutlets(value.customOutlets);
  if (!customOutlets) return null;
  // A fixed outlet id, or the id of a custom outlet saved in this same value (as Rust validates it).
  const customIds = new Set(customOutlets.map((entry) => entry.id));
  const knownOutlet: OutletIdCheck = (id) => isOutletId(id) || customIds.has(id);
  const topics = parseWeights(value.topics, isNewsTopicId, MAX_NEWS_TOPICS, nowMs);
  const outlets = parseWeights(value.outlets, knownOutlet, MAX_NEWS_OUTLETS, nowMs);
  const followed = parseIdList(value.followed, isNewsTopicId, MAX_NEWS_TOPICS) as NewsTopic[] | null;
  const muted = parseIdList(value.muted, isNewsTopicId, MAX_NEWS_TOPICS) as NewsTopic[] | null;
  const hiddenOutlets = parseIdList(value.hiddenOutlets, knownOutlet, MAX_NEWS_OUTLETS);
  if (!topics || !outlets || !followed || !muted || !hiddenOutlets) return null;
  if (muted.some((topic) => followed.includes(topic))) return null;

  if (!Array.isArray(value.dismissed) || value.dismissed.length > MAX_NEWS_DISMISSED) return null;
  const dismissed: NewsDismissal[] = [];
  const dismissedTopics = new Set<string>();
  for (const entry of value.dismissed) {
    if (!isObject(entry) || !hasOnly(entry, ['topic', 'at'])) return null;
    if (!isNewsTopicId(entry.topic) || dismissedTopics.has(entry.topic) || !validAt(entry.at, nowMs)) return null;
    dismissedTopics.add(entry.topic);
    dismissed.push({ topic: entry.topic as NewsTopic, at: entry.at });
  }

  if (!Array.isArray(value.read) || value.read.length > MAX_NEWS_READ) return null;
  const read: NewsReadEntry[] = [];
  const readIds = new Set<string>();
  for (const entry of value.read) {
    if (!isObject(entry) || !hasOnly(entry, ['id', 'at'])) return null;
    if (typeof entry.id !== 'string' || !/^[0-9a-f]{16}$/.test(entry.id) || readIds.has(entry.id) || !validAt(entry.at, nowMs)) return null;
    readIds.add(entry.id);
    read.push({ id: entry.id, at: entry.at });
  }

  const reader = value.reader;
  if (!isObject(reader) || !hasOnly(reader, ['size', 'width'])) return null;
  if (!(READER_SIZES as readonly unknown[]).includes(reader.size) || !(READER_WIDTHS as readonly unknown[]).includes(reader.width)) return null;

  const state: NewsState = {
    version: 1,
    learning: value.learning,
    topics,
    outlets,
    followed,
    muted,
    hiddenOutlets,
    dismissed,
    read,
    reader: { size: reader.size as ReaderSize, width: reader.width as ReaderWidth },
    customOutlets
  };
  return newsStateBytes(state) > MAX_NEWS_STATE_BYTES ? null : state;
}

/** UTF-8 size of the serialized state: the quantity the 16 KiB cap applies to. */
export function newsStateBytes(state: NewsState): number {
  return new TextEncoder().encode(JSON.stringify(state)).length;
}

/** `parseNewsState`, or a fresh default when the value is rejected (nothing is repaired). */
export function newsStateOrDefault(value: unknown, isOutletId: OutletIdCheck = isOutletIdShape, nowMs: number = Date.now()): NewsState {
  return parseNewsState(value, isOutletId, nowMs) ?? freshNewsState();
}

/** The state with `read` pruned of entries older than 72 h and cut to the newest 200 (the renderer prunes before saving). */
export function pruneRead(read: readonly NewsReadEntry[], nowMs: number): NewsReadEntry[] {
  return read
    .filter((entry) => nowMs - entry.at <= NEWS_READ_TTL_MS)
    .sort((a, b) => b.at - a.at)
    .slice(0, MAX_NEWS_READ);
}
