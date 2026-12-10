// View helpers for the island News tab: defensive readers for the `news_feed` and `news_article` results, the IPC error
// kind, the feed-state rule, the section pills and the Home layout model, the "re-rank only below the acted row" rule and
// the image sniffing. Pure functions, no IPC and no DOM; the domain rules (ranking, decay, state shape) live in
// src/features/island/newsRank.ts and newsModel.ts, the text in newsFormat.ts.
import type { NewsArticle, NewsArticleStatus, NewsBlock, NewsSpan } from '../../ipc/bindings';
import {
  NEWS_LOCAL_LABEL,
  NEWS_TOPICS,
  NEWS_TOPIC_LABELS,
  isNewsTopicId,
  storyMs,
  type NewsCluster,
  type NewsFeed,
  type NewsOutlet,
  type NewsState,
  type NewsStory,
  type NewsTopic
} from '../../features/island/newsModel.js';
import {
  homeTopicSections,
  localLeads,
  rankForYou,
  topStories,
  visibleStories,
  type RankedStory,
  type TopicSection,
  type TopStory,
  type VisibleCluster
} from '../../features/island/newsRank.js';

export type { NewsArticle, NewsArticleStatus, NewsBlock, NewsSpan };

const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value);
const str = (value: unknown) => (typeof value === 'string' ? value : '');
const strOrNull = (value: unknown) => (typeof value === 'string' && value !== '' ? value : null);
const numOrNull = (value: unknown) => (typeof value === 'number' && Number.isFinite(value) ? value : null);

// ------------------------------------------------------------------------------------------------ errors

export type NewsErrorKind =
  | 'offline'
  | 'timeout'
  | 'badResponse'
  | 'notFound'
  | 'invalidInput'
  | 'shuttingDown'
  | 'tooManyOutlets'
  | 'duplicateOutlet'
  | 'unreachable'
  | 'notAFeed';
const KINDS: readonly string[] = [
  'offline',
  'timeout',
  'notFound',
  'invalidInput',
  'shuttingDown',
  'badResponse',
  'tooManyOutlets',
  'duplicateOutlet',
  'unreachable',
  'notAFeed'
];

/** Why adding a custom outlet failed, as the Following UI words it. `busy` is raised in the renderer (one add at a time). */
export type AddOutletErrorKind = 'invalidUrl' | 'tooMany' | 'duplicate' | 'unreachable' | 'notAFeed' | 'shuttingDown' | 'busy' | 'failed';
/** Why removing a custom outlet failed. */
export type RemoveOutletErrorKind = 'notFound' | 'shuttingDown' | 'failed';

/** Maps the IPC error of `news_add_outlet` to the UI kind. Anything unrecognised is `failed`. */
export function addOutletErrorKind(error: unknown): AddOutletErrorKind {
  switch (errorKind(error)) {
    case 'invalidInput':
      return 'invalidUrl';
    case 'tooManyOutlets':
      return 'tooMany';
    case 'duplicateOutlet':
      return 'duplicate';
    case 'unreachable':
    case 'offline':
    case 'timeout':
      return 'unreachable';
    case 'notAFeed':
      return 'notAFeed';
    case 'shuttingDown':
      return 'shuttingDown';
    default:
      return 'failed';
  }
}

/** Maps the IPC error of `news_remove_outlet` to the UI kind. */
export function removeOutletErrorKind(error: unknown): RemoveOutletErrorKind {
  const kind = errorKind(error);
  return kind === 'notFound' || kind === 'shuttingDown' ? kind : 'failed';
}

/** The IPC error's NewsError kind (`details.kind`), defaulting to a bad response. */
export function errorKind(error: unknown): NewsErrorKind {
  const kind = isRecord(error) && isRecord(error.details) ? error.details.kind : undefined;
  return typeof kind === 'string' && KINDS.includes(kind) ? (kind as NewsErrorKind) : 'badResponse';
}

/** True for the Stale revision conflict of `save_news_state` (the controller re-reads and retries). */
export const isStale = (error: unknown): boolean => isRecord(error) && error.code === 'stale';

// ------------------------------------------------------------------------------------------------ readers

const HEX16 = /^[0-9a-f]{16}$/;

function readStory(value: unknown): NewsStory | null {
  if (!isRecord(value)) return null;
  const { id, outletId, title, topic, clusterId } = value;
  if (typeof id !== 'string' || !HEX16.test(id) || typeof outletId !== 'string' || typeof title !== 'string' || title === '') return null;
  if (!isNewsTopicId(topic)) return null;
  return {
    id,
    outletId,
    outletName: str(value.outletName) || outletId,
    title,
    summary: str(value.summary),
    publishedMs: numOrNull(value.publishedMs),
    topic,
    local: value.local === true,
    clusterId: typeof clusterId === 'string' && clusterId !== '' ? clusterId : id,
    imageId: strOrNull(value.imageId)
  };
}

/** One outlet (a feed entry or the answer of `news_add_outlet`), or null when it has no id. */
export function readNewsOutlet(value: unknown): NewsOutlet | null {
  if (!isRecord(value)) return null;
  const id = str(value.id);
  return id ? { id, name: str(value.name) || id, iconId: strOrNull(value.iconId), custom: value.custom === true } : null;
}

/**
 * The feed, or null when the shape is not one (a malformed answer is an error, never a crash). Stories that are not
 * stories are dropped one by one; clusters and outlets are read leniently (an absent list is empty).
 */
export function readNewsFeed(value: unknown): NewsFeed | null {
  if (!isRecord(value) || !Array.isArray(value.stories)) return null;
  const stories = value.stories.map(readStory).filter((story): story is NewsStory => story !== null);
  const ids = new Set(stories.map((story) => story.id));
  const clusters: NewsCluster[] = (Array.isArray(value.clusters) ? value.clusters : []).filter(isRecord).flatMap((cluster) => {
    const memberIds = (Array.isArray(cluster.memberIds) ? cluster.memberIds : []).filter((id): id is string => typeof id === 'string' && ids.has(id));
    const leadId = str(cluster.leadId);
    if (memberIds.length === 0 || !ids.has(leadId) || !isNewsTopicId(cluster.topic)) return [];
    return [{
      id: str(cluster.id) || leadId,
      leadId,
      memberIds,
      outletCount: Math.max(1, Math.trunc(numOrNull(cluster.outletCount) ?? 1)),
      topic: cluster.topic,
      local: cluster.local === true
    }];
  });
  const outlets: NewsOutlet[] = (Array.isArray(value.outlets) ? value.outlets : []).flatMap((outlet) => {
    const read = readNewsOutlet(outlet);
    return read ? [read] : [];
  });
  return {
    stories,
    clusters,
    outlets,
    fetchedAtMs: numOrNull(value.fetchedAtMs),
    failedOutlets: (Array.isArray(value.failedOutlets) ? value.failedOutlets : []).filter((id): id is string => typeof id === 'string'),
    stale: value.stale === true,
    localRegion: strOrNull(value.localRegion)
  };
}

function readSpan(value: unknown): NewsSpan | null {
  if (!isRecord(value)) return null;
  const text = str(value.text);
  if (value.kind === 'text' || value.kind === 'em' || value.kind === 'strong') return { kind: value.kind, text };
  if (value.kind === 'link') return { kind: 'link', text, host: str(value.host) };
  return null;
}

function readBlock(value: unknown): NewsBlock | null {
  if (!isRecord(value)) return null;
  if (value.kind === 'paragraph') {
    return { kind: 'paragraph', spans: (Array.isArray(value.spans) ? value.spans : []).map(readSpan).filter((span): span is NewsSpan => span !== null) };
  }
  if (value.kind === 'heading') return { kind: 'heading', level: value.level === 3 ? 3 : 2, text: str(value.text) };
  if (value.kind === 'quote') return { kind: 'quote', text: str(value.text) };
  if (value.kind === 'list') {
    return { kind: 'list', ordered: value.ordered === true, items: (Array.isArray(value.items) ? value.items : []).filter((item): item is string => typeof item === 'string') };
  }
  if (value.kind === 'image') {
    const imageId = str(value.imageId);
    return imageId ? { kind: 'image', imageId, alt: str(value.alt), caption: strOrNull(value.caption) } : null;
  }
  return null;
}

/** The article, or null when the shape is not one. Blocks of an unknown kind are dropped; nothing is ever HTML. */
export function readNewsArticle(value: unknown): NewsArticle | null {
  if (!isRecord(value)) return null;
  const status = value.status;
  if (status !== 'ok' && status !== 'paywall' && status !== 'unsupported') return null;
  return {
    status,
    title: str(value.title),
    byline: strOrNull(value.byline),
    dek: strOrNull(value.dek),
    publishedMs: numOrNull(value.publishedMs),
    readMinutes: Math.max(1, Math.trunc(numOrNull(value.readMinutes) ?? 1)),
    summary: (Array.isArray(value.summary) ? value.summary : []).filter((line): line is string => typeof line === 'string' && line !== '').slice(0, 3),
    blocks: (Array.isArray(value.blocks) ? value.blocks : []).map(readBlock).filter((block): block is NewsBlock => block !== null),
    heroImageId: strOrNull(value.heroImageId),
    partial: value.partial === true
  };
}

// ------------------------------------------------------------------------------------------------ feed state

export type NewsFeedState = 'loading' | 'failed' | 'offline' | 'empty' | 'ready';

/**
 * Which feed state the tab shows (plan 3.8): loading with no feed yet; failed with an error and no feed; the offline
 * banner over a usable feed when a fetch failed or Rust sent the previous feed again (`stale`); empty when no story is
 * visible after the explicit filters; otherwise ready (partial failures stay silent, see `failedOutlets`).
 */
export function feedState(input: { feed: NewsFeed | null; loading: boolean; error: NewsErrorKind | null; state: NewsState }): NewsFeedState {
  const { feed, loading, error, state } = input;
  if (!feed) return error ? 'failed' : 'loading';
  if (visibleStories(feed.stories, state).length === 0) return loading && feed.stories.length === 0 ? 'loading' : 'empty';
  return error || feed.stale ? 'offline' : 'ready';
}

// ------------------------------------------------------------------------------------------------ sections

export type NewsSectionId = 'home' | 'foryou' | 'following' | 'local' | NewsTopic;

export interface NewsSectionPill {
  id: NewsSectionId;
  label: string;
}

/** Home, For you, Following, Local (only with a region), then the unmuted topics in their fixed order. */
export function sectionPills(state: NewsState, localRegion: string | null): NewsSectionPill[] {
  const pills: NewsSectionPill[] = [
    { id: 'home', label: 'Home' },
    { id: 'foryou', label: 'For you' },
    { id: 'following', label: 'Following' }
  ];
  if (localRegion) pills.push({ id: 'local', label: NEWS_LOCAL_LABEL });
  for (const topic of NEWS_TOPICS) if (!state.muted.includes(topic)) pills.push({ id: topic, label: NEWS_TOPIC_LABELS[topic] });
  return pills;
}

export const HOME_TOP = 4;
export const HOME_FOR_YOU = 5;
export const HOME_LOCAL = 2;
export const TOP_PILL_LIMIT = 12;

export interface NewsHome {
  top: TopStory[];
  forYou: RankedStory[];
  local: VisibleCluster[];
  topics: TopicSection[];
}

/** Home (plan 3.2): Top stories, For you without those clusters, Local and three topic sections. */
export function buildHome(stories: readonly NewsStory[], state: NewsState, nowMs: number, hasLocal: boolean): NewsHome {
  const top = topStories(stories, state, nowMs, HOME_TOP);
  const shown = new Set(top.map((entry) => entry.cluster.id));
  const forYou = rankForYou(stories, state, nowMs, { limit: HOME_FOR_YOU, excludeClusterIds: shown });
  const taken = new Set(shown);
  for (const row of forYou) taken.add(row.cluster.id);
  return {
    top,
    forYou,
    local: hasLocal ? localLeads(stories, state, HOME_LOCAL) : [],
    topics: homeTopicSections(stories, state, nowMs, { excludeClusterIds: taken })
  };
}

/**
 * The For you list after a menu action (plan 3.7): rows up to and including the acted one keep their place (those still
 * present), everything below follows the new ranking, so the row under the pointer never moves. `pinnedIds` are cluster
 * ids in their old order; a row whose cluster vanished (a hidden outlet) is gone at once.
 */
export function pinRanking(ranked: readonly RankedStory[], pinnedIds: readonly string[]): RankedStory[] {
  if (pinnedIds.length === 0) return [...ranked];
  const byCluster = new Map(ranked.map((row) => [row.cluster.id, row]));
  const head = pinnedIds.flatMap((id) => {
    const row = byCluster.get(id);
    return row ? [row] : [];
  });
  const kept = new Set(head.map((row) => row.cluster.id));
  return [...head, ...ranked.filter((row) => !kept.has(row.cluster.id))];
}

/** The cluster ids up to and including `clusterId` in a ranked list (empty when it is not there). */
export function pinThrough(ranked: readonly RankedStory[], clusterId: string): string[] {
  const at = ranked.findIndex((row) => row.cluster.id === clusterId);
  return at < 0 ? [] : ranked.slice(0, at + 1).map((row) => row.cluster.id);
}

// ------------------------------------------------------------------------------------------------ full coverage

export interface NewsCoverage {
  lead: NewsStory;
  /** Every visible member, newest first (Top coverage). */
  newest: NewsStory[];
  /** Oldest first (Timeline). */
  oldest: NewsStory[];
  outletCount: number;
  topic: NewsTopic;
}

/** The members of a cluster for the Full coverage view, or null when the cluster is gone or fully hidden. */
export function coverageOf(stories: readonly NewsStory[], state: NewsState, clusterId: string): NewsCoverage | null {
  const members = visibleStories(stories, state).filter((story) => (story.clusterId || story.id) === clusterId);
  if (members.length === 0) return null;
  const newest = [...members].sort((a, b) => storyMs(b) - storyMs(a) || (a.id < b.id ? -1 : 1));
  const lead = newest.find((story) => story.id === clusterId) ?? newest[0];
  return { lead, newest, oldest: [...newest].reverse(), outletCount: new Set(newest.map((story) => story.outletId)).size, topic: lead.topic };
}

/** "N stories today" source: stories per outlet that are newer than 24 h. */
export function storiesTodayByOutlet(stories: readonly NewsStory[], nowMs: number): Map<string, number> {
  const counts = new Map<string, number>();
  for (const story of stories) {
    if (nowMs - storyMs(story) > 86_400_000) continue;
    counts.set(story.outletId, (counts.get(story.outletId) ?? 0) + 1);
  }
  return counts;
}

// ------------------------------------------------------------------------------------------------ images

/** The MIME type of image bytes by their magic number, or null (an unknown image is never shown). */
export function sniffImageType(bytes: ArrayBuffer | Uint8Array): string | null {
  const b = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
  if (b.length >= 3 && b[0] === 0xff && b[1] === 0xd8 && b[2] === 0xff) return 'image/jpeg';
  if (b.length >= 8 && b[0] === 0x89 && b[1] === 0x50 && b[2] === 0x4e && b[3] === 0x47) return 'image/png';
  if (b.length >= 4 && b[0] === 0x47 && b[1] === 0x49 && b[2] === 0x46 && b[3] === 0x38) return 'image/gif';
  if (b.length >= 12 && b[0] === 0x52 && b[1] === 0x49 && b[2] === 0x46 && b[3] === 0x46 && b[8] === 0x57 && b[9] === 0x45 && b[10] === 0x42 && b[11] === 0x50) return 'image/webp';
  if (b.length >= 4 && b[0] === 0 && b[1] === 0 && b[2] === 1 && b[3] === 0) return 'image/x-icon';
  return null;
}

/**
 * The name shown for a user-added outlet: `Name (host)`, the same text Rust's `outlets::shown_name` produces, so a feed that
 * calls itself after a real outlet cannot pass for it. A name that already ends with `(host)` (Rust's own output) is kept
 * as it is, and an unparsable address leaves the plain name.
 */
export function shownOutletName(name: string, feedUrl: string): string {
  let host = '';
  try {
    host = new URL(feedUrl).hostname.toLowerCase();
  } catch {
    return name;
  }
  if (!host) return name;
  return name.endsWith(`(${host})`) ? name : `${name} (${host})`;
}

/** A monogram for an outlet without a favicon: its first letter or digit, upper-cased. */
export function outletMonogram(name: string): string {
  const match = /[\p{L}\p{N}]/u.exec(name);
  return match ? match[0].toUpperCase() : '?';
}
