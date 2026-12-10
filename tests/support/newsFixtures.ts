// Fixtures for the island News tab: a wire-shaped `news_feed` result (stories, clusters, outlets), a `news_article` result per
// status, the IPC error Rust raises (`details.kind`), a saved `news` section value and a tiny PNG for `news_image`. Shared by the
// component tests and the browser harness (tests/browser/island-panel/main.ts). Ids are 16 lowercase hex characters, like Rust's.
import type { NewsArticle, NewsFeed, NewsState, NewsStory } from '../../src/ipc/bindings';

export const HOUR = 3_600_000;
export const hex = (n: number): string => n.toString(16).padStart(16, '0');

export const OUTLETS = [
  { id: 'northwind', name: 'Northwind Daily', iconId: hex(9001), custom: false },
  { id: 'signal', name: 'Signal & Noise', iconId: hex(9002), custom: false },
  { id: 'harbor', name: 'Harbor Post', iconId: null, custom: false },
  { id: 'orbit', name: 'Orbit Weekly', iconId: null, custom: false },
  { id: 'meridian', name: 'Meridian Wire', iconId: null, custom: false }
] as const;

type Spec = { n: number; outlet: (typeof OUTLETS)[number]['id']; topic: NewsStory['topic']; ageH: number; title: string; cluster?: number; local?: boolean; image?: boolean };

// n is the story's id; `cluster` (another story's n) joins that story's cluster, whose lead is that story.
const SPECS: Spec[] = [
  { n: 1, outlet: 'northwind', topic: 'world', ageH: 1, title: 'Harbour tunnel plan approved after a long council debate', image: true },
  { n: 2, outlet: 'harbor', topic: 'world', ageH: 2, title: 'Council approves harbour tunnel after debate', cluster: 1 },
  { n: 3, outlet: 'meridian', topic: 'world', ageH: 3, title: 'Tunnel vote ends long council debate', cluster: 1 },
  { n: 4, outlet: 'signal', topic: 'tech', ageH: 2, title: 'Chipmaker unveils a quieter laptop processor', image: true },
  { n: 5, outlet: 'northwind', topic: 'tech', ageH: 4, title: 'Laptop processor from chipmaker draws early praise', cluster: 4 },
  { n: 6, outlet: 'orbit', topic: 'space', ageH: 3, title: 'Lunar lander completes a soft touchdown near the south pole' },
  { n: 7, outlet: 'orbit', topic: 'science', ageH: 5, title: 'Researchers map a new coral reef in deep water' },
  { n: 8, outlet: 'meridian', topic: 'business', ageH: 6, title: 'Retail sales edge higher as shoppers return' },
  { n: 9, outlet: 'harbor', topic: 'climate', ageH: 7, title: 'Coastal towns plan for higher tides' },
  { n: 10, outlet: 'signal', topic: 'health', ageH: 8, title: 'Trial shows promise for a simple blood test' },
  { n: 11, outlet: 'northwind', topic: 'sports', ageH: 3, title: 'Late goal lifts the home side into the final' },
  { n: 12, outlet: 'harbor', topic: 'world', ageH: 1.5, title: 'Ferry service resumes after overnight storm', local: true },
  { n: 13, outlet: 'northwind', topic: 'world', ageH: 5, title: 'Library reopens its refurbished reading room', local: true },
  { n: 14, outlet: 'meridian', topic: 'tech', ageH: 9, title: 'Open standard for home devices gains new members' }
];

export interface NewsFeedOptions {
  nowMs?: number;
  stale?: boolean;
  failedOutlets?: string[];
  localRegion?: string | null;
  /** User-added outlets listed in the feed's outlets (no stories of their own). */
  customOutlets?: Array<{ id: string; name: string }>;
  /** Keep only these story numbers (for example `[]` for an empty feed). */
  only?: number[];
}

export function newsFeed(options: NewsFeedOptions = {}): NewsFeed {
  const { nowMs = Date.now(), stale = false, failedOutlets = [], localRegion = 'Seattle', only, customOutlets = [] } = options;
  const specs = SPECS.filter((spec) => !only || only.includes(spec.n));
  const byN = new Map(specs.map((spec) => [spec.n, spec]));
  const stories: NewsStory[] = specs.map((spec) => ({
    id: hex(spec.n),
    outletId: spec.outlet,
    outletName: OUTLETS.find((outlet) => outlet.id === spec.outlet)!.name,
    title: spec.title,
    summary: `${spec.title}. A short description for the row.`,
    publishedMs: Math.round(nowMs - spec.ageH * HOUR),
    topic: spec.topic,
    local: spec.local === true,
    clusterId: hex(spec.cluster && byN.has(spec.cluster) ? spec.cluster : spec.n),
    imageId: spec.image ? hex(8000 + spec.n) : null
  }));
  const groups = new Map<string, NewsStory[]>();
  for (const story of stories) groups.set(story.clusterId, [...(groups.get(story.clusterId) ?? []), story]);
  const clusters = [...groups].map(([id, members]) => {
    const sorted = [...members].sort((a, b) => (b.publishedMs ?? 0) - (a.publishedMs ?? 0));
    const lead = sorted.find((story) => story.id === id) ?? sorted[0];
    return { id, leadId: lead.id, memberIds: sorted.map((story) => story.id), outletCount: new Set(sorted.map((story) => story.outletId)).size, topic: lead.topic, local: lead.local };
  });
  return {
    stories: [...stories].sort((a, b) => (b.publishedMs ?? 0) - (a.publishedMs ?? 0)),
    clusters,
    outlets: [...OUTLETS.map((outlet) => ({ ...outlet })), ...customOutlets.map((outlet) => ({ id: outlet.id, name: outlet.name, iconId: null, custom: true }))],
    fetchedAtMs: nowMs,
    failedOutlets,
    stale,
    localRegion
  };
}

/** The IPC error Rust raises for a news command (`details.kind`, no URL or id in the message). */
export type NewsFailureKind = 'offline' | 'timeout' | 'badResponse' | 'notFound' | 'invalidInput' | 'tooManyOutlets' | 'duplicateOutlet' | 'unreachable' | 'notAFeed';

export function newsFailure(kind: NewsFailureKind): { code: string; message: string; details: { kind: string } } {
  const messages: Record<NewsFailureKind, string> = {
    offline: 'The news sources could not be reached',
    timeout: 'The news sources took too long',
    badResponse: 'A news source sent an unusable answer',
    notFound: 'That story is no longer available',
    invalidInput: 'That news request is not valid',
    tooManyOutlets: 'You can add at most five outlets',
    duplicateOutlet: 'That outlet is already added',
    unreachable: 'That address could not be reached',
    notAFeed: 'That address is not a news feed'
  };
  const codes: Record<NewsFailureKind, string> = {
    offline: 'unavailable',
    timeout: 'timeout',
    badResponse: 'unavailable',
    notFound: 'notFound',
    invalidInput: 'invalid',
    tooManyOutlets: 'invalid',
    duplicateOutlet: 'invalid',
    unreachable: 'unavailable',
    notAFeed: 'invalid'
  };
  return { code: codes[kind], message: messages[kind], details: { kind } };
}

export function newsArticle(status: NewsArticle['status'] = 'ok', over: Partial<NewsArticle> = {}): NewsArticle {
  const base: NewsArticle = {
    status,
    title: 'Harbour tunnel plan approved after a long council debate',
    byline: 'By Ada Reporter',
    dek: 'The vote ended a debate that began last spring.',
    publishedMs: Date.now() - HOUR,
    readMinutes: 3,
    summary: ['The council approved the tunnel plan on Tuesday.', 'Work could begin next year.'],
    blocks: [
      { kind: 'paragraph', spans: [{ kind: 'text', text: 'The council voted 7 to 2 to approve the plan, ' }, { kind: 'strong', text: 'ending' }, { kind: 'text', text: ' a long debate.' }] },
      { kind: 'heading', level: 2, text: 'What happens next' },
      { kind: 'paragraph', spans: [{ kind: 'text', text: 'Engineers will publish a schedule in the spring.' }, { kind: 'link', text: 'The full plan', host: 'example.test' }] },
      { kind: 'quote', text: 'It was time to decide.' },
      { kind: 'list', ordered: false, items: ['Design review', 'Permits', 'Tender'] }
    ],
    heroImageId: hex(8001),
    partial: false
  };
  if (status === 'paywall') return { ...base, blocks: base.blocks.slice(0, 1), summary: [], ...over };
  if (status === 'unsupported') return { ...base, blocks: [], summary: [], dek: null, ...over };
  return { ...base, ...over };
}

/** A saved `news` section value (every rule of `validate_news` holds). */
export function newsState(over: Partial<NewsState> = {}): NewsState {
  return { version: 1, learning: true, topics: {}, outlets: {}, followed: [], muted: [], hiddenOutlets: [], dismissed: [], read: [], reader: { size: 'm', width: 'normal' }, ...over };
}

/** A 1x1 PNG (what `news_image` returns in the harnesses). */
export const PNG_1X1 = Uint8Array.from([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01,
  0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
  0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82
]);
