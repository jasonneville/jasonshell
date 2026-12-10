// News custom outlets (P3-B) in the renderer model and view helpers: the strict parse of `customOutlets` mirrors Rust
// `validate_news` (shape, caps, duplicates, https-only, ids allowed in weights and hidden outlets), the error-kind mapping of
// `news_add_outlet` / `news_remove_outlet`, and the `custom` flag of a feed outlet.
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  MAX_CUSTOM_OUTLETS,
  freshNewsState,
  isCustomFeedUrl,
  newsStateBytes,
  outletValidator,
  parseNewsState
} from '../dist-tests/features/island/newsModel.js';
import { addOutletErrorKind, errorKind, readNewsFeed, readNewsOutlet, removeOutletErrorKind } from '../dist-tests/components/island/newsView.js';

const NOW = 1_765_190_000_000;
const base = (over = {}) => ({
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
  ...over
});
const entry = (n, over = {}) => ({ id: `u${n.toString(16).padStart(8, '0')}`, name: `Outlet ${n}`, feedUrl: `https://site${n}.example.org/rss`, ...over });
const parse = (value, known) => parseNewsState(value, known, NOW);

test('a section without customOutlets reads as an empty list (sections saved before P3-B stay valid)', () => {
  const state = parse(base());
  assert.deepEqual(state.customOutlets, []);
  assert.deepEqual(freshNewsState().customOutlets, []);
});

test('customOutlets keeps up to five valid entries in order', () => {
  const list = [1, 2, 3, 4, 5].map((n) => entry(n));
  assert.equal(MAX_CUSTOM_OUTLETS, 5);
  assert.deepEqual(parse(base({ customOutlets: list })).customOutlets, list);
  assert.equal(parse(base({ customOutlets: [...list, entry(6)] })), null, 'over the cap');
  assert.deepEqual(parse(base({ customOutlets: [] })).customOutlets, []);
});

test('customOutlets rejects bad shapes, ids, names and addresses (never repairs)', () => {
  const bad = [
    'nope',
    {},
    [null],
    [[]],
    [{ id: 'u00000001', name: 'A' }],
    [{ ...entry(1), extra: true }],
    [entry(1, { id: 'bbc' })],
    [entry(1, { id: 'U00000001' })],
    [entry(1, { id: 'u0000000g' })],
    [entry(1, { id: 'u000000012' })],
    [entry(1, { name: '' })],
    [entry(1, { name: ' padded' })],
    [entry(1, { name: 'x'.repeat(41) })],
    [entry(1, { name: 'bad\nname' })],
    [entry(1, { name: 5 })],
    [entry(1, { feedUrl: 'http://site1.example.org/rss' })],
    [entry(1, { feedUrl: 'site1.example.org/rss' })],
    [entry(1, { feedUrl: 'https://user@site1.example.org/rss' })],
    [entry(1, { feedUrl: 'https://site1.example.org:8443/rss' })],
    [entry(1, { feedUrl: 'https://127.0.0.1/rss' })],
    [entry(1, { feedUrl: 'https://[::1]/rss' })],
    [entry(1, { feedUrl: 'https://localhost/rss' })],
    [entry(1, { feedUrl: 'https://printer.local/rss' })],
    [entry(1, { feedUrl: 'https://wiki.internal/rss' })],
    [entry(1, { feedUrl: 'https://intranet/rss' })],
    [entry(1, { feedUrl: `https://site1.example.org/${'a'.repeat(600)}` })],
    [entry(1, { feedUrl: 'https://site1.example.org/a b' })],
    [entry(1, { feedUrl: 5 })],
    [entry(1), entry(1)],
    [entry(1), entry(2, { feedUrl: entry(1).feedUrl })]
  ];
  for (const customOutlets of bad) assert.equal(parse(base({ customOutlets })), null, JSON.stringify(customOutlets));
});

test('an outlet id in weights or hidden outlets is accepted when the same value lists it as custom, else by the known list', () => {
  const custom = entry(7);
  const known = outletValidator(['bbc']);
  const weight = { w: 0.2, at: NOW };
  assert.equal(parse(base({ hiddenOutlets: [custom.id] }), known), null, 'unknown without the list');
  assert.equal(parse(base({ outlets: { [custom.id]: weight } }), known), null);
  const state = parse(base({ customOutlets: [custom], hiddenOutlets: [custom.id, 'bbc'], outlets: { [custom.id]: weight } }), known);
  assert.deepEqual(state.hiddenOutlets, [custom.id, 'bbc']);
  assert.deepEqual(state.outlets[custom.id], weight);
});

test('the 16 KiB cap counts the custom list', () => {
  const state = parse(base({ customOutlets: [1, 2, 3, 4, 5].map((n) => entry(n)) }));
  assert.ok(newsStateBytes(state) < 16 * 1024);
});

test('isCustomFeedUrl mirrors the stored-address rules', () => {
  for (const ok of ['https://example.com/feed', 'https://feeds.example.co.uk/rss.xml?x=1', 'HTTPS://Example.com/', 'https://xn--bcher-kva.example/rss']) {
    assert.equal(isCustomFeedUrl(ok), true, ok);
  }
  for (const no of ['', 'http://example.com/', 'https://example.com:8443/', 'https://a@example.com/', 'https://1.2.3.4/', 'https://[::1]/', 'https://localhost/', 'https://a.local/', 'https://example/', 'https://example.com/#frag', 'https://example.com/a b', null, 3]) {
    assert.equal(isCustomFeedUrl(no), false, String(no));
  }
});

test('the add and remove error kinds map from Rust details.kind', () => {
  const rust = (kind) => ({ code: 'invalid', details: { kind } });
  assert.equal(addOutletErrorKind(rust('invalidInput')), 'invalidUrl');
  assert.equal(addOutletErrorKind(rust('tooManyOutlets')), 'tooMany');
  assert.equal(addOutletErrorKind(rust('duplicateOutlet')), 'duplicate');
  assert.equal(addOutletErrorKind(rust('unreachable')), 'unreachable');
  assert.equal(addOutletErrorKind(rust('offline')), 'unreachable');
  assert.equal(addOutletErrorKind(rust('timeout')), 'unreachable');
  assert.equal(addOutletErrorKind(rust('notAFeed')), 'notAFeed');
  assert.equal(addOutletErrorKind(rust('shuttingDown')), 'shuttingDown');
  assert.equal(addOutletErrorKind(rust('badResponse')), 'failed');
  assert.equal(addOutletErrorKind(rust('weird')), 'failed');
  assert.equal(addOutletErrorKind(null), 'failed');
  assert.equal(removeOutletErrorKind(rust('notFound')), 'notFound');
  assert.equal(removeOutletErrorKind(rust('shuttingDown')), 'shuttingDown');
  assert.equal(removeOutletErrorKind(rust('invalidInput')), 'failed');
  assert.equal(errorKind(rust('notAFeed')), 'notAFeed');
});

test('a feed outlet reads its custom flag (absent means false) and the add answer reads as an outlet', () => {
  const feed = readNewsFeed({
    stories: [],
    outlets: [{ id: 'bbc', name: 'BBC', iconId: null }, { id: 'u00000001', name: 'Mine', iconId: 'abc', custom: true }, { name: 'no id' }]
  });
  assert.deepEqual(feed.outlets.map((outlet) => [outlet.id, outlet.custom]), [['bbc', false], ['u00000001', true]]);
  assert.deepEqual(readNewsOutlet({ id: 'u00000002', name: 'N', iconId: null, custom: true }), { id: 'u00000002', name: 'N', iconId: null, custom: true });
  assert.equal(readNewsOutlet({ name: 'x' }), null);
  assert.equal(readNewsOutlet('x'), null);
});
