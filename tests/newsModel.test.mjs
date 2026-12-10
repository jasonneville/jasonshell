// News tab pure model: topic ids, the strict `news` section parse (rejects, never clamps), carousel widening.
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  DEFAULT_NEWS_STATE,
  MAX_NEWS_READ,
  NEWS_LOCAL_LABEL,
  NEWS_TOPICS,
  NEWS_TOPIC_IDS,
  freshNewsState,
  isOutletIdShape,
  newsStateBytes,
  newsStateOrDefault,
  outletValidator,
  parseNewsState,
  pruneRead,
  topicLabel
} from '../dist-tests/features/island/newsModel.js';
import { ISLAND_TABS, openingTab, requestedTab, tabForDigit } from '../dist-tests/features/island/carousel.js';

const NOW = 1_765_190_000_000;
const hex = (n) => n.toString(16).padStart(16, '0');
const valid = (over = {}) => ({
  version: 1,
  learning: true,
  topics: { tech: { w: 0.45, at: NOW } },
  outlets: { sn: { w: 0.3, at: NOW } },
  followed: ['tech'],
  muted: [],
  hiddenOutlets: [],
  dismissed: [{ topic: 'space', at: NOW }],
  read: [{ id: '9f1c2a7b3d4e5f60', at: NOW }],
  reader: { size: 'm', width: 'normal' },
  customOutlets: [],
  ...over
});
const parse = (value) => parseNewsState(value, isOutletIdShape, NOW);

test('topic ids are the eight wire topics in order; local is a flag, never a topic', () => {
  assert.deepEqual([...NEWS_TOPICS], ['tech', 'science', 'space', 'world', 'business', 'climate', 'health', 'sports']);
  assert.deepEqual([...NEWS_TOPIC_IDS], [...NEWS_TOPICS]);
  assert.equal(topicLabel('tech'), 'Tech');
  assert.equal(topicLabel('local'), '');
  assert.equal(NEWS_LOCAL_LABEL, 'Local');
  assert.equal(topicLabel('nope'), '');
});

test('local is not a topic: topics, followed, muted and dismissed reject it (Rust validate_news)', () => {
  assert.equal(parse(valid({ topics: { local: { w: 0.1, at: NOW } } })), null);
  assert.equal(parse(valid({ followed: ['local'] })), null);
  assert.equal(parse(valid({ muted: ['local'] })), null);
  assert.equal(parse(valid({ dismissed: [{ topic: 'local', at: NOW }] })), null);
});

test('hidden outlets and outlet weights are checked against the feed outlets when a validator is given', () => {
  const known = outletValidator(['sn']);
  assert.ok(parseNewsState(valid({ hiddenOutlets: ['sn'] }), known, NOW));
  assert.equal(parseNewsState(valid({ hiddenOutlets: ['zz'] }), known, NOW), null);
  assert.equal(parseNewsState(valid({ outlets: { zz: { w: 0.1, at: NOW } } }), known, NOW), null);
});

test('DEFAULT_NEWS_STATE is the empty learning state and parses back to itself', () => {
  assert.deepEqual(DEFAULT_NEWS_STATE, {
    version: 1, learning: true, topics: {}, outlets: {}, followed: [], muted: [], hiddenOutlets: [], dismissed: [], read: [],
    reader: { size: 'm', width: 'normal' }, customOutlets: []
  });
  assert.deepEqual(parse(DEFAULT_NEWS_STATE), DEFAULT_NEWS_STATE);
  assert.deepEqual(freshNewsState(), DEFAULT_NEWS_STATE);
  assert.notEqual(freshNewsState(), freshNewsState());
});

test('a valid state is accepted unchanged and never mutated', () => {
  const value = valid({ muted: ['sports'], hiddenOutlets: ['nw'], reader: { size: 'xl', width: 'wide' } });
  const copy = structuredClone(value);
  assert.deepEqual(parse(value), value);
  assert.deepEqual(value, copy);
});

test('rejects non-objects, wrong version and wrong learning type', () => {
  for (const bad of [null, undefined, 3, 'x', [], valid({ version: 2 }), valid({ version: '1' }), valid({ learning: 'yes' }), valid({ learning: undefined })]) {
    assert.equal(parse(bad), null, JSON.stringify(bad));
  }
});

test('rejects unknown keys at every level', () => {
  assert.equal(parse(valid({ extra: 1 })), null);
  assert.equal(parse(valid({ topics: { tech: { w: 0.1, at: NOW, x: 1 } } })), null);
  assert.equal(parse(valid({ dismissed: [{ topic: 'space', at: NOW, x: 1 }] })), null);
  assert.equal(parse(valid({ read: [{ id: hex(1), at: NOW, x: 1 }] })), null);
  assert.equal(parse(valid({ reader: { size: 'm', width: 'normal', x: 1 } })), null);
});

test('rejects missing sections', () => {
  for (const key of ['learning', 'topics', 'outlets', 'followed', 'muted', 'hiddenOutlets', 'dismissed', 'read', 'reader']) {
    const value = valid();
    delete value[key];
    assert.equal(parse(value), null, key);
  }
});

test('weights outside [-1, 1] or non-finite are rejected, never clamped', () => {
  for (const w of [1.0001, -1.0001, 2, Number.NaN, Infinity, -Infinity, '0.5', null]) {
    assert.equal(parse(valid({ topics: { tech: { w, at: NOW } } })), null, String(w));
    assert.equal(parse(valid({ outlets: { sn: { w, at: NOW } } })), null, String(w));
  }
  assert.ok(parse(valid({ topics: { tech: { w: 1, at: NOW } } })));
  assert.ok(parse(valid({ topics: { tech: { w: -1, at: NOW } } })));
});

test('at must be a non-negative finite time, at most one day ahead', () => {
  const day = 86_400_000;
  assert.ok(parse(valid({ topics: { tech: { w: 0, at: NOW + day } } })));
  for (const at of [-1, NOW + day + 1, Number.NaN, Infinity, '1', null]) {
    assert.equal(parse(valid({ topics: { tech: { w: 0, at } } })), null, String(at));
    assert.equal(parse(valid({ dismissed: [{ topic: 'space', at }] })), null, String(at));
    assert.equal(parse(valid({ read: [{ id: hex(1), at }] })), null, String(at));
  }
});

test('unknown topic and outlet ids are rejected; the outlet allowlist is injectable', () => {
  assert.equal(parse(valid({ topics: { cooking: { w: 0, at: NOW } } })), null);
  assert.equal(parse(valid({ followed: ['cooking'] })), null);
  assert.equal(parse(valid({ muted: ['cooking'] })), null);
  assert.equal(parse(valid({ dismissed: [{ topic: 'cooking', at: NOW }] })), null);
  assert.equal(parse(valid({ outlets: { 'BAD ID': { w: 0, at: NOW } } })), null);
  assert.equal(parse(valid({ hiddenOutlets: ['Bad Id'] })), null);
  const known = outletValidator(['sn', 'nw']);
  assert.ok(parseNewsState(valid({ hiddenOutlets: ['nw'] }), known, NOW));
  assert.equal(parseNewsState(valid({ hiddenOutlets: ['zz'] }), known, NOW), null);
  assert.equal(parseNewsState(valid({ outlets: { zz: { w: 0, at: NOW } } }), known, NOW), null);
});

test('duplicates are rejected and muted must be disjoint from followed', () => {
  assert.equal(parse(valid({ followed: ['tech', 'tech'] })), null);
  assert.equal(parse(valid({ muted: ['sports', 'sports'] })), null);
  assert.equal(parse(valid({ hiddenOutlets: ['sn', 'sn'] })), null);
  assert.equal(parse(valid({ followed: ['tech'], muted: ['tech'] })), null);
  assert.equal(parse(valid({ dismissed: [{ topic: 'space', at: NOW }, { topic: 'space', at: NOW }] })), null);
  assert.equal(parse(valid({ read: [{ id: hex(1), at: NOW }, { id: hex(1), at: NOW }] })), null);
});

test('lists over their caps are rejected', () => {
  const ids = Array.from({ length: 33 }, (_, i) => `o${i}`);
  assert.equal(parse(valid({ hiddenOutlets: ids })), null);
  assert.equal(parse(valid({ outlets: Object.fromEntries(ids.map((id) => [id, { w: 0, at: NOW }])) })), null);
  assert.ok(parse(valid({ hiddenOutlets: ids.slice(0, 32) })));
  assert.ok(parse(valid({ read: Array.from({ length: MAX_NEWS_READ }, (_, i) => ({ id: hex(i), at: NOW })) })));
  assert.equal(parse(valid({ read: Array.from({ length: MAX_NEWS_READ + 1 }, (_, i) => ({ id: hex(i), at: NOW })) })), null);
  assert.equal(parse(valid({ dismissed: Array.from({ length: 17 }, () => ({ topic: 'space', at: NOW })) })), null);
});

test('read ids must be 16 lowercase hex characters', () => {
  for (const id of ['', 'abc', 'ABCDEF0123456789', '9f1c2a7b3d4e5f6', '9f1c2a7b3d4e5f601', '9f1c2a7b3d4e5g60', 7, null]) {
    assert.equal(parse(valid({ read: [{ id, at: NOW }] })), null, String(id));
  }
});

test('reader size and width must be known', () => {
  for (const size of ['xs', 'M', '', null]) assert.equal(parse(valid({ reader: { size, width: 'normal' } })), null);
  for (const width of ['wider', 'NORMAL', '', null]) assert.equal(parse(valid({ reader: { size: 'm', width } })), null);
  assert.equal(parse(valid({ reader: null })), null);
});

test('the 16 KiB byte counter counts UTF-8 of the serialized state', () => {
  const bytes = newsStateBytes(parse(valid()));
  assert.equal(bytes, Buffer.byteLength(JSON.stringify(parse(valid()))));
  assert.ok(bytes > 0 && bytes < 16 * 1024);
  // A maximal legal state stays far below the cap, so the cap is a backstop and never a clamp.
  const maximal = valid({
    topics: Object.fromEntries(NEWS_TOPIC_IDS.map((id) => [id, { w: -0.123456789, at: NOW }])),
    read: Array.from({ length: MAX_NEWS_READ }, (_, i) => ({ id: hex(i), at: NOW }))
  });
  assert.ok(parse(maximal));
});

test('newsStateOrDefault repairs nothing: a rejected value gives a fresh default', () => {
  assert.deepEqual(newsStateOrDefault(valid({ topics: { tech: { w: 5, at: NOW } } }), isOutletIdShape, NOW), freshNewsState());
  assert.deepEqual(newsStateOrDefault(valid(), isOutletIdShape, NOW), valid());
});

test('pruneRead drops entries older than 72 h and keeps the newest 200', () => {
  const hour = 3_600_000;
  const read = [{ id: hex(1), at: NOW - 73 * hour }, { id: hex(2), at: NOW - 71 * hour }, { id: hex(3), at: NOW - hour }];
  assert.deepEqual(pruneRead(read, NOW).map((entry) => entry.id), [hex(3), hex(2)]);
  const many = Array.from({ length: 250 }, (_, i) => ({ id: hex(i), at: NOW - i * 1000 }));
  const pruned = pruneRead(many, NOW);
  assert.equal(pruned.length, 200);
  assert.equal(pruned[0].id, hex(0));
});

test('the carousel has News as its third tab', () => {
  assert.deepEqual([...ISLAND_TABS], ['media', 'weather', 'news']);
  assert.equal(tabForDigit(ISLAND_TABS, '3'), 'news');
  assert.equal(tabForDigit(ISLAND_TABS, '4'), null);
  assert.equal(openingTab('news', false), 'news');
  assert.equal(openingTab('news', true), 'media');
  assert.equal(requestedTab({ payload: { tab: 'news' } }), 'news');
  assert.equal(requestedTab({ payload: { tab: 'maps' } }), null);
});

test('timestamps must be whole milliseconds (Rust reads them as i64)', () => {
  assert.equal(parse(valid({ topics: { tech: { w: 0.45, at: NOW + 0.5 } } })), null);
  assert.equal(parse(valid({ read: [{ id: '9f1c2a7b3d4e5f60', at: NOW + 0.5 }] })), null);
  assert.ok(parse(valid({ topics: { tech: { w: 0.45, at: NOW } } })));
});
