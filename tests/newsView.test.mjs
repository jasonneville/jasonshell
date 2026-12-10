// News view helpers (src/components/island/newsView.ts): the defensive feed and article readers, the error kind, the feed-state
// rule, the section pills, the Home model, the pinned re-rank and the image sniffing.
import assert from 'node:assert/strict';
import test from 'node:test';
import { freshNewsState } from '../dist-tests/features/island/newsModel.js';
import {
  buildHome, coverageOf, errorKind, feedState, isStale, outletMonogram, pinRanking, pinThrough, readNewsArticle, readNewsFeed, sectionPills, shownOutletName, sniffImageType
} from '../dist-tests/components/island/newsView.js';
import { rankForYou } from '../dist-tests/features/island/newsRank.js';

const NOW = 1_765_190_000_000;
const H = 3_600_000;
const hex = (n) => n.toString(16).padStart(16, '0');
const story = (n, over = {}) => ({ id: hex(n), outletId: 'a', outletName: 'A', title: `Story ${n}`, summary: '', publishedMs: NOW - H, topic: 'world', local: false, clusterId: hex(n), imageId: null, ...over });
const feed = (stories, over = {}) => ({ stories, clusters: [], outlets: [{ id: 'a', name: 'A', iconId: null }], fetchedAtMs: NOW, failedOutlets: [], stale: false, localRegion: null, ...over });

test('shownOutletName mirrors Rust shown_name: Name (host), never doubled, plain when the address is unusable', () => {
  assert.equal(shownOutletName('BBC News', 'https://Blog.Example.org/feed.xml'), 'BBC News (blog.example.org)');
  assert.equal(shownOutletName('BBC News (blog.example.org)', 'https://blog.example.org/feed.xml'), 'BBC News (blog.example.org)');
  assert.equal(shownOutletName('n3.example.com', 'https://n3.example.com/rss'), 'n3.example.com (n3.example.com)');
  assert.equal(shownOutletName('X (other.org)', 'https://blog.example.org/f'), 'X (other.org) (blog.example.org)');
  assert.equal(shownOutletName('Plain', 'not a url'), 'Plain');
});

test('errorKind reads details.kind and defaults to badResponse; isStale reads the code', () => {
  assert.equal(errorKind({ details: { kind: 'offline' } }), 'offline');
  assert.equal(errorKind({ details: { kind: 'timeout' } }), 'timeout');
  assert.equal(errorKind({ details: { kind: 'notFound' } }), 'notFound');
  assert.equal(errorKind({ details: { kind: 'weird' } }), 'badResponse');
  assert.equal(errorKind(null), 'badResponse');
  assert.equal(errorKind(new Error('x')), 'badResponse');
  assert.equal(isStale({ code: 'stale' }), true);
  assert.equal(isStale({ code: 'io' }), false);
});

test('readNewsFeed accepts a feed, drops bad stories one by one and rejects a non-feed', () => {
  assert.equal(readNewsFeed(null), null);
  assert.equal(readNewsFeed({ stories: 'x' }), null);
  const read = readNewsFeed({
    stories: [story(1), { ...story(2), topic: 'local' }, { ...story(3), id: 'XYZ' }, { ...story(4), title: '' }, story(5, { local: true, imageId: hex(7) })],
    clusters: [{ id: hex(1), leadId: hex(1), memberIds: [hex(1), hex(9)], outletCount: 2, topic: 'world', local: false }, { id: 'x', leadId: 'nope', memberIds: [], outletCount: 1, topic: 'world', local: false }],
    outlets: [{ id: 'a', name: 'A', iconId: null }, { name: 'no id' }],
    fetchedAtMs: NOW, failedOutlets: ['a', 3], stale: true, localRegion: 'Seattle'
  });
  assert.deepEqual(read.stories.map((s) => s.id), [hex(1), hex(5)]);
  assert.equal(read.stories[1].local, true);
  assert.equal(read.stories[1].imageId, hex(7));
  assert.deepEqual(read.clusters.map((c) => c.memberIds), [[hex(1)]]);
  assert.deepEqual(read.outlets.map((o) => o.id), ['a']);
  assert.deepEqual(read.failedOutlets, ['a']);
  assert.equal(read.stale, true);
  assert.equal(read.localRegion, 'Seattle');
});

test('readNewsArticle keeps typed blocks only and caps the summary at 3', () => {
  assert.equal(readNewsArticle({ status: 'weird' }), null);
  const article = readNewsArticle({
    status: 'ok', title: 'T', byline: null, dek: '', publishedMs: 5, readMinutes: 0, summary: ['a', 'b', 'c', 'd', ''],
    blocks: [
      { kind: 'paragraph', spans: [{ kind: 'text', text: 'x' }, { kind: 'link', text: 'l', host: 'h.test' }, { kind: 'script', text: 'no' }] },
      { kind: 'heading', level: 5, text: 'H' }, { kind: 'html', html: '<b>' }, { kind: 'image', imageId: '', alt: '' }, { kind: 'image', imageId: hex(1), alt: 'a', caption: 'c' },
      { kind: 'list', ordered: true, items: ['1', 2] }
    ],
    heroImageId: hex(2)
  });
  assert.equal(article.readMinutes, 1);
  assert.equal(article.partial, false);
  assert.equal(readNewsArticle({ status: 'ok', title: 'T', partial: true, blocks: [] }).partial, true);
  assert.equal(readNewsArticle({ status: 'ok', title: 'T', partial: 'yes', blocks: [] }).partial, false);
  assert.equal(article.dek, null);
  assert.deepEqual(article.summary, ['a', 'b', 'c']);
  assert.deepEqual(article.blocks.map((b) => b.kind), ['paragraph', 'heading', 'image', 'list']);
  assert.equal(article.blocks[0].spans.length, 2);
  assert.equal(article.blocks[1].level, 2);
  assert.deepEqual(article.blocks[3].items, ['1']);
});

test('feedState: loading, failed, offline, empty, ready', () => {
  const state = freshNewsState();
  const f = feed([story(1)]);
  assert.equal(feedState({ feed: null, loading: true, error: null, state }), 'loading');
  assert.equal(feedState({ feed: null, loading: false, error: 'offline', state }), 'failed');
  assert.equal(feedState({ feed: f, loading: false, error: null, state }), 'ready');
  assert.equal(feedState({ feed: f, loading: true, error: null, state }), 'ready');
  assert.equal(feedState({ feed: f, loading: false, error: 'timeout', state }), 'offline');
  assert.equal(feedState({ feed: feed([story(1)], { stale: true }), loading: false, error: null, state }), 'offline');
  assert.equal(feedState({ feed: feed([story(1)], { failedOutlets: ['a'] }), loading: false, error: null, state }), 'ready', 'partial is silent');
  assert.equal(feedState({ feed: f, loading: false, error: null, state: { ...state, hiddenOutlets: ['a'] } }), 'empty');
  assert.equal(feedState({ feed: feed([]), loading: false, error: null, state }), 'empty');
});

test('sectionPills: Local only with a region; muted topics are hidden; fixed order', () => {
  const state = freshNewsState();
  assert.deepEqual(sectionPills(state, null).map((p) => p.id), ['home', 'foryou', 'following', 'tech', 'science', 'space', 'world', 'business', 'climate', 'health', 'sports']);
  const ids = sectionPills({ ...state, muted: ['space'] }, 'Seattle').map((p) => p.id);
  assert.deepEqual(ids.slice(0, 5), ['home', 'foryou', 'following', 'local', 'tech']);
  assert.equal(ids.includes('space'), false);
  assert.equal(sectionPills(state, 'Seattle').find((p) => p.id === 'local').label, 'Local');
});

test('buildHome: top first, For you excludes top clusters, local and topic sections follow', () => {
  const stories = [
    story(1, { topic: 'tech' }), story(2, { outletId: 'b', topic: 'tech', clusterId: hex(1) }), story(3, { outletId: 'c', topic: 'science' }),
    story(4, { topic: 'world', local: true }), story(5, { outletId: 'd', topic: 'sports' }), story(6, { outletId: 'e', topic: 'space' }), story(7, { outletId: 'f', topic: 'health' })
  ];
  const home = buildHome(stories, freshNewsState(), NOW, true);
  assert.equal(home.top[0].cluster.id, hex(1));
  const topIds = new Set(home.top.map((t) => t.cluster.id));
  assert.equal(home.forYou.some((row) => topIds.has(row.cluster.id)), false);
  assert.deepEqual(home.local.map((c) => c.lead.id), [hex(4)]);
  assert.equal(home.topics.length, 3);
  assert.equal(buildHome(stories, freshNewsState(), NOW, false).local.length, 0);
});

test('pinRanking keeps the pinned head in place, re-ranks the rest and drops vanished clusters', () => {
  const stories = [1, 2, 3, 4, 5].map((n) => story(n, { outletId: `o${n}`, publishedMs: NOW - n * H }));
  const ranked = rankForYou(stories, freshNewsState(), NOW);
  const pinned = pinThrough(ranked, ranked[1].cluster.id);
  assert.equal(pinned.length, 2);
  const reversed = [...ranked].reverse();
  const out = pinRanking(reversed, pinned);
  assert.deepEqual(out.slice(0, 2).map((r) => r.cluster.id), pinned);
  assert.equal(out.length, 5);
  assert.deepEqual(pinRanking(ranked.slice(1), pinned).map((r) => r.cluster.id).slice(0, 1), [pinned[1]]);
  assert.deepEqual(pinRanking(ranked, []).map((r) => r.cluster.id), ranked.map((r) => r.cluster.id));
  assert.deepEqual(pinThrough(ranked, 'missing'), []);
});

test('coverageOf lists visible members newest first and oldest first, with the lead and outlet count', () => {
  const stories = [story(1, { publishedMs: NOW - 3 * H }), story(2, { outletId: 'b', clusterId: hex(1), publishedMs: NOW - H }), story(3, { outletId: 'c', clusterId: hex(1), publishedMs: NOW - 2 * H })];
  const coverage = coverageOf(stories, freshNewsState(), hex(1));
  assert.deepEqual(coverage.newest.map((s) => s.id), [hex(2), hex(3), hex(1)]);
  assert.deepEqual(coverage.oldest.map((s) => s.id), [hex(1), hex(3), hex(2)]);
  assert.equal(coverage.lead.id, hex(1));
  assert.equal(coverage.outletCount, 3);
  assert.equal(coverageOf(stories, { ...freshNewsState(), hiddenOutlets: ['a', 'b', 'c'] }, hex(1)), null);
  assert.equal(coverageOf(stories, freshNewsState(), 'zz'), null);
});

test('sniffImageType reads magic numbers only', () => {
  assert.equal(sniffImageType(Uint8Array.from([0xff, 0xd8, 0xff, 0xe0])), 'image/jpeg');
  assert.equal(sniffImageType(Uint8Array.from([0x89, 0x50, 0x4e, 0x47, 0, 0, 0, 0])), 'image/png');
  assert.equal(sniffImageType(Uint8Array.from([0x47, 0x49, 0x46, 0x38, 0x39])), 'image/gif');
  assert.equal(sniffImageType(Uint8Array.from([0x52, 0x49, 0x46, 0x46, 0, 0, 0, 0, 0x57, 0x45, 0x42, 0x50])), 'image/webp');
  assert.equal(sniffImageType(Uint8Array.from([0, 0, 1, 0, 1])), 'image/x-icon');
  assert.equal(sniffImageType(Uint8Array.from([0x3c, 0x73, 0x76, 0x67])), null, 'svg is never shown');
  assert.equal(sniffImageType(new ArrayBuffer(0)), null);
});

test('outletMonogram is the first letter or digit, upper-cased', () => {
  assert.equal(outletMonogram('northwind Daily'), 'N');
  assert.equal(outletMonogram('  7 News'), '7');
  assert.equal(outletMonogram('***'), '?');
});

test('buildHome: no cluster repeats across Top stories, For you, Local-free topic sections', () => {
  const topics = ['tech', 'science', 'space', 'world', 'business', 'climate', 'health', 'sports'];
  const stories = Array.from({ length: 40 }, (_, i) => story(i + 1, { outletId: `o${i % 7}`, outletName: `O${i % 7}`, topic: topics[i % topics.length], publishedMs: NOW - (i + 1) * H }));
  const home = buildHome(stories, freshNewsState(), NOW, false);
  const ids = [
    ...home.top.map((entry) => entry.cluster.id),
    ...home.forYou.map((row) => row.cluster.id),
    ...home.topics.flatMap((section) => section.leads.map((lead) => lead.id))
  ];
  assert.ok(home.forYou.length > 0 && home.topics.some((section) => section.leads.length > 0));
  assert.equal(new Set(ids).size, ids.length, 'a cluster shows once on Home');
});
