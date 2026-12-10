/**
 * Pure personalisation for the island News tab (docs/plans/island-news-tab.md section 6). No DOM, no IPC, no clock
 * reads: every function takes `nowMs`. Deterministic for a given feed and state. Never mutates its inputs.
 */
import {
  MAX_NEWS_DISMISSED,
  NEWS_TOPICS,
  freshNewsState,
  isNewsTopicId,
  pruneRead,
  storyMs,
  type NewsState,
  type NewsStory,
  type NewsTopic,
  type NewsWeight
} from './newsModel.js';

const HOUR_MS = 3_600_000;
const DAY_MS = 86_400_000;
export const HALF_LIFE_MS = 14 * DAY_MS;
export const EXPLORE = 0.2;
export const FOR_YOU_LIMIT = 30;
export const SUGGEST_ON = 0.35;
export const SUGGEST_OFF = 0.25;
export const DISMISS_TTL_MS = 30 * DAY_MS;
const FOLLOW_BONUS = 0.4;
const TOPIC_RUN_FADE = [1, 0.7, 0.5, 0.4] as const;

const isIn = (list: readonly string[], id: string) => list.includes(id);
const clamp = (value: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, value));

// ------------------------------------------------------------------------------------------------ 6.1 decay and 6.2 signals

/** The effective weight: `w * 0.5 ^ ((now - at) / 14 days)`. Missing, non-finite or future-stamped input is handled. */
export function decayed(weight: NewsWeight | null | undefined, nowMs: number): number {
  if (!weight || !Number.isFinite(weight.w) || !Number.isFinite(weight.at) || !Number.isFinite(nowMs)) return 0;
  const elapsed = Math.max(0, nowMs - weight.at);
  return weight.w * Math.pow(0.5, elapsed / HALF_LIFE_MS);
}

export type NewsSignal = 'open' | 'bounce' | 'dwell-mid' | 'dwell-long' | 'dwell-end' | 'more' | 'fewer';

/** `[topic delta, outlet delta]` per signal (section 6.2). A reader dwell of 8 to 45 s is no signal at all. */
export const SIGNAL_DELTAS: Readonly<Record<NewsSignal, readonly [number, number]>> = {
  open: [0.12, 0.036],
  bounce: [-0.06, -0.018],
  'dwell-mid': [0.05, 0.015],
  'dwell-long': [0.08, 0.024],
  'dwell-end': [0.08, 0.024],
  more: [0.3, 0.09],
  fewer: [-0.3, -0.09]
};

/** The signal for a reader close: dwell seconds and scroll progress (0..100). `null` for 8 to 45 s (no change). */
export function signalForDwell(seconds: number, progressPercent = 0): NewsSignal | null {
  if (!Number.isFinite(seconds) || seconds < 0) return null;
  if (progressPercent >= 90 || seconds > 120) return 'dwell-long';
  if (seconds < 8) return 'bounce';
  if (seconds < 45) return null;
  return 'dwell-mid';
}

function bump(table: Record<string, NewsWeight>, key: string, delta: number, nowMs: number): Record<string, NewsWeight> {
  const next = clamp(decayed(table[key], nowMs) + delta, -1, 1);
  return { ...table, [key]: { w: next, at: nowMs } };
}

/**
 * The state after one signal on a story's topic and outlet. Writes start from the decayed value:
 * `w' = clamp(eff + delta, -1, 1)`, `at' = now`. Ignored (same state object) while learning is paused.
 */
export function applySignal(state: NewsState, signal: NewsSignal, topic: string, outletId: string, nowMs: number): NewsState {
  if (!state.learning) return state;
  const delta = SIGNAL_DELTAS[signal];
  if (!delta) return state;
  return {
    ...state,
    topics: isNewsTopicId(topic) ? bump(state.topics, topic, delta[0], nowMs) : state.topics,
    outlets: outletId ? bump(state.outlets, outletId, delta[1], nowMs) : state.outlets
  };
}

// ------------------------------------------------------------------------------------------------ 6.3 score

export const effTopic = (state: NewsState, topic: string, nowMs: number): number => decayed(state.topics[topic], nowMs);
export const effOutlet = (state: NewsState, outletId: string, nowMs: number): number => decayed(state.outlets[outletId], nowMs);

/** `1 + clamp(0.8 * (effTopic + 0.4 * followed) + 0.3 * effOutlet, -0.6, +1.0)`: always within [0.4, 2.0]. */
export function affinity(state: NewsState, topic: string, outletId: string, nowMs: number): number {
  const followed = isIn(state.followed, topic) ? 1 : 0;
  const raw = 0.8 * (effTopic(state, topic, nowMs) + FOLLOW_BONUS * followed) + 0.3 * effOutlet(state, outletId, nowMs);
  return 1 + clamp(raw, -0.6, 1.0);
}

export const recency = (publishedMs: number, nowMs: number): number => Math.pow(0.5, Math.max(0, nowMs - publishedMs) / HOUR_MS / 12);
export const pop = (distinctOutlets: number): number => Math.min(1, (Math.max(1, distinctOutlets) - 1) / 5);

/** A cluster of visible stories with its lead. */
export interface VisibleCluster {
  id: string;
  lead: NewsStory;
  /** Visible members, newest first (the lead included). */
  members: NewsStory[];
  /** Distinct outlets among the visible members. */
  outletCount: number;
}

const newerFirst = (a: NewsStory, b: NewsStory) => storyMs(b) - storyMs(a) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0);

/** Stories that survive the explicit filters: hidden outlets and (unless `keepMuted`) muted topics. */
export function visibleStories(stories: readonly NewsStory[], state: NewsState, keepMuted = false): NewsStory[] {
  return stories.filter((story) => !isIn(state.hiddenOutlets, story.outletId) && (keepMuted || !isIn(state.muted, story.topic)));
}

/** Groups visible stories by `clusterId`. The lead is the story whose id is the cluster id when visible, else the newest. */
export function visibleClusters(stories: readonly NewsStory[], state: NewsState): VisibleCluster[] {
  const groups = new Map<string, NewsStory[]>();
  for (const story of visibleStories(stories, state)) {
    const key = story.clusterId || story.id;
    const group = groups.get(key);
    if (group) group.push(story);
    else groups.set(key, [story]);
  }
  const out: VisibleCluster[] = [];
  for (const [id, group] of groups) {
    const members = [...group].sort(newerFirst);
    const lead = members.find((story) => story.id === id) ?? members[0];
    out.push({ id, lead, members, outletCount: new Set(members.map((story) => story.outletId)).size });
  }
  return out;
}

/** `base = recency * (0.4 + pop)`. */
export function baseScore(cluster: VisibleCluster, nowMs: number): number {
  return recency(storyMs(cluster.lead), nowMs) * (0.4 + pop(cluster.outletCount));
}

/** `score = base * affinity`. */
export function scoreOf(cluster: VisibleCluster, state: NewsState, nowMs: number): number {
  return baseScore(cluster, nowMs) * affinity(state, cluster.lead.topic, cluster.lead.outletId, nowMs);
}

// ------------------------------------------------------------------------------------------------ 6.4 / 6.7 For you

export type NewsReason = { kind: 'new' } | { kind: 'follow'; topic: string } | { kind: 'read'; topic: string };

export interface RankedStory {
  cluster: VisibleCluster;
  story: NewsStory;
  score: number;
  reason: NewsReason | null;
}

const byScoreThenNewestThenId = (aScore: number, bScore: number, a: NewsStory, b: NewsStory) => bScore - aScore || newerFirst(a, b);

/** The reason line of a row (section 6.7): New for you, You follow X, Because you read X, or none. */
export function reasonFor(state: NewsState, story: NewsStory, nowMs: number, exploration = false): NewsReason | null {
  if (exploration) return { kind: 'new' };
  if (isIn(state.followed, story.topic)) return { kind: 'follow', topic: story.topic };
  if (effTopic(state, story.topic, nowMs) >= 0.3) return { kind: 'read', topic: story.topic };
  return null;
}

export interface RankOptions {
  limit?: number;
  /** Cluster ids already shown above (for example Top stories on Home). */
  excludeClusterIds?: ReadonlySet<string>;
}

/** The For you list: greedy selection with an exploration slot every 5th row, an outlet cap and a topic-run fade. */
export function rankForYou(stories: readonly NewsStory[], state: NewsState, nowMs: number, options: RankOptions = {}): RankedStory[] {
  const limit = options.limit ?? FOR_YOU_LIMIT;
  const excluded = options.excludeClusterIds;
  const pool = visibleClusters(stories, state).filter((cluster) => !cluster.lead.local && !(excluded?.has(cluster.id) ?? false));
  const scores = new Map(pool.map((cluster) => [cluster.id, scoreOf(cluster, state, nowMs)]));
  const bases = new Map(pool.map((cluster) => [cluster.id, baseScore(cluster, nowMs)]));
  const out: RankedStory[] = [];
  const outletCounts = new Map<string, number>();
  const exploreEvery = Math.round(1 / EXPLORE);

  const take = (cluster: VisibleCluster, reason: NewsReason | null) => {
    pool.splice(pool.indexOf(cluster), 1);
    outletCounts.set(cluster.lead.outletId, (outletCounts.get(cluster.lead.outletId) ?? 0) + 1);
    out.push({ cluster, story: cluster.lead, score: scores.get(cluster.id) ?? 0, reason });
  };

  while (pool.length > 0 && out.length < limit) {
    const slot = out.length + 1;
    if (slot % exploreEvery === 0) {
      let pick: VisibleCluster | null = null;
      for (const cluster of pool) {
        const topic = cluster.lead.topic;
        if (isIn(state.followed, topic) || isIn(state.muted, topic)) continue;
        if (Math.abs(effTopic(state, topic, nowMs)) >= 0.15) continue;
        if (!pick || byScoreThenNewestThenId(bases.get(cluster.id) ?? 0, bases.get(pick.id) ?? 0, cluster.lead, pick.lead) < 0) pick = cluster;
      }
      if (pick) {
        take(pick, { kind: 'new' });
        continue;
      }
    }
    const last = out[out.length - 1]?.story.topic;
    let run = 0;
    for (let i = out.length - 1; i >= 0 && out[i].story.topic === last; i--) run += 1;
    let best: VisibleCluster | null = null;
    let bestAdj = Number.NEGATIVE_INFINITY;
    for (const cluster of pool) {
      let adj = scores.get(cluster.id) ?? 0;
      if ((outletCounts.get(cluster.lead.outletId) ?? 0) >= 2) adj *= 0.5;
      if (last !== undefined && cluster.lead.topic === last) adj *= TOPIC_RUN_FADE[Math.min(run, 3)];
      if (best === null || adj > bestAdj || (adj === bestAdj && newerFirst(cluster.lead, best.lead) < 0)) {
        best = cluster;
        bestAdj = adj;
      }
    }
    if (!best) break;
    take(best, reasonFor(state, best.lead, nowMs));
  }
  return out;
}

// ------------------------------------------------------------------------------------------------ 6.6 Top stories

export interface TopStory {
  cluster: VisibleCluster;
  story: NewsStory;
  score: number;
}

/**
 * Top stories: `base * (1 + 0.15 * (clusterSize - 1))` over cluster leads. Never personalised: hidden outlets and muted
 * topics still apply, learned weights and follows never do. Local stories are not top stories.
 */
export function topStories(stories: readonly NewsStory[], state: NewsState, nowMs: number, limit = 4): TopStory[] {
  return visibleClusters(stories, state)
    .filter((cluster) => !cluster.lead.local)
    .map((cluster) => ({ cluster, story: cluster.lead, score: baseScore(cluster, nowMs) * (1 + 0.15 * (cluster.members.length - 1)) }))
    .sort((a, b) => byScoreThenNewestThenId(a.score, b.score, a.story, b.story))
    .slice(0, Math.max(0, limit));
}

// ------------------------------------------------------------------------------------------------ 6.8 suggestions, 6.9 sections

const topicOrder = (topic: string) => NEWS_TOPICS.indexOf(topic as NewsTopic);

/**
 * Topics to suggest: effTopic >= 0.35, not followed, not muted, not dismissed within 30 days. `previous` (the topics
 * suggested last time) gives the hysteresis: a previous suggestion stays until effTopic falls below 0.25.
 */
export function suggestedTopics(state: NewsState, nowMs: number, previous: readonly string[] = []): NewsTopic[] {
  const out: { topic: NewsTopic; eff: number }[] = [];
  for (const topic of NEWS_TOPICS) {
    if (isIn(state.followed, topic) || isIn(state.muted, topic)) continue;
    if (state.dismissed.some((entry) => entry.topic === topic && nowMs - entry.at < DISMISS_TTL_MS)) continue;
    const eff = effTopic(state, topic, nowMs);
    if (eff >= SUGGEST_ON || (previous.includes(topic) && eff >= SUGGEST_OFF)) out.push({ topic, eff });
  }
  return out.sort((a, b) => b.eff - a.eff || topicOrder(a.topic) - topicOrder(b.topic)).map((entry) => entry.topic);
}

export interface TopicSection {
  topic: NewsTopic;
  /** Up to `perSection` cluster leads ranked by `base` (may be empty when the feed has none for the topic). */
  leads: VisibleCluster[];
}

/** The leads of one topic, ranked by `base` only (no personal weight), newest then id on ties. */
export function topicLeads(stories: readonly NewsStory[], state: NewsState, topic: string, nowMs: number, limit = 2, excluded?: ReadonlySet<string>): VisibleCluster[] {
  return visibleClusters(stories, state)
    .filter((cluster) => cluster.lead.topic === topic && !cluster.lead.local && !(excluded?.has(cluster.id) ?? false))
    .sort((a, b) => byScoreThenNewestThenId(baseScore(a, nowMs), baseScore(b, nowMs), a.lead, b.lead))
    .slice(0, Math.max(0, limit));
}

/** The Local section: cluster leads flagged `local`, newest first (hidden outlets still apply). */
export function localLeads(stories: readonly NewsStory[], state: NewsState, limit = 30): VisibleCluster[] {
  return visibleClusters(stories, state)
    .filter((cluster) => cluster.lead.local)
    .sort((a, b) => newerFirst(a.lead, b.lead))
    .slice(0, Math.max(0, limit));
}

const FILL_TOPICS: readonly NewsTopic[] = ['tech', 'science', 'world'];

/** The topics of Home's topic sections: followed first (by effTopic), then topics with positive effTopic, then Tech, Science, World. */
export function homeTopics(state: NewsState, nowMs: number, count = 3): NewsTopic[] {
  const eligible = NEWS_TOPICS.filter((topic) => !isIn(state.muted, topic));
  const byEff = (a: NewsTopic, b: NewsTopic) => effTopic(state, b, nowMs) - effTopic(state, a, nowMs) || topicOrder(a) - topicOrder(b);
  const picked: NewsTopic[] = [];
  const add = (topics: readonly NewsTopic[]) => {
    for (const topic of topics) if (picked.length < count && !picked.includes(topic)) picked.push(topic);
  };
  add(eligible.filter((topic) => isIn(state.followed, topic)).sort(byEff));
  add(eligible.filter((topic) => !isIn(state.followed, topic) && effTopic(state, topic, nowMs) > 0).sort(byEff));
  add(FILL_TOPICS.filter((topic) => !isIn(state.muted, topic)));
  add(eligible.sort(byEff));
  return picked;
}

/** Home's topic sections: 3 topics, each with 2 cluster leads ranked by `base`. */
export function homeTopicSections(stories: readonly NewsStory[], state: NewsState, nowMs: number, options: { count?: number; perSection?: number; excludeClusterIds?: ReadonlySet<string> } = {}): TopicSection[] {
  return homeTopics(state, nowMs, options.count ?? 3).map((topic) => ({
    topic,
    leads: topicLeads(stories, state, topic, nowMs, options.perSection ?? 2, options.excludeClusterIds)
  }));
}

// ------------------------------------------------------------------------------------------------ explicit actions (6.10)

const unique = <T extends string>(list: readonly T[], add: T): T[] => (list.includes(add) ? [...list] : [...list, add]);

/** Follow a topic (un-mutes it; the suggestion for it is cleared). */
export function followTopic(state: NewsState, topic: string): NewsState {
  if (!isNewsTopicId(topic)) return state;
  return {
    ...state,
    followed: unique(state.followed, topic),
    muted: state.muted.filter((id) => id !== topic),
    dismissed: state.dismissed.filter((entry) => entry.topic !== topic)
  };
}

export function unfollowTopic(state: NewsState, topic: string): NewsState {
  return { ...state, followed: state.followed.filter((id) => id !== topic) };
}

/** Dismiss a suggestion: one entry per topic, newest kept within the cap. */
export function dismissSuggestion(state: NewsState, topic: string, nowMs: number): NewsState {
  if (!isNewsTopicId(topic)) return state;
  const rest = state.dismissed.filter((entry) => entry.topic !== topic && nowMs - entry.at < DISMISS_TTL_MS);
  return { ...state, dismissed: [...rest, { topic, at: nowMs }].slice(-MAX_NEWS_DISMISSED) };
}

export function hideOutlet(state: NewsState, outletId: string): NewsState {
  return { ...state, hiddenOutlets: unique(state.hiddenOutlets, outletId) };
}

export function showOutlet(state: NewsState, outletId: string): NewsState {
  return { ...state, hiddenOutlets: state.hiddenOutlets.filter((id) => id !== outletId) };
}

export function setLearning(state: NewsState, learning: boolean): NewsState {
  return { ...state, learning };
}

/** Marks a story read (newest first, unique, pruned to 72 h and 200 entries). Read marks are kept even while learning is paused. */
export function markRead(state: NewsState, storyId: string, nowMs: number): NewsState {
  if (!/^[0-9a-f]{16}$/.test(storyId)) return state;
  const rest = state.read.filter((entry) => entry.id !== storyId);
  return { ...state, read: pruneRead([{ id: storyId, at: nowMs }, ...rest], nowMs) };
}

/** Forget: clears the learned weights, `read` and `dismissed`; keeps `followed`, `muted`, `hiddenOutlets`, `reader`. */
export function forgetReading(state: NewsState): NewsState {
  const fresh = freshNewsState();
  return { ...state, topics: fresh.topics, outlets: fresh.outlets, read: fresh.read, dismissed: fresh.dismissed };
}
