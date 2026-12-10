// News ranking: docs/plans/island-news-tab.md section 6 (decay, signals, affinity, worked numbers, For you, Top stories).
import assert from 'node:assert/strict';
import test from 'node:test';
import { freshNewsState } from '../dist-tests/features/island/newsModel.js';
import {
  affinity,
  applySignal,
  decayed,
  dismissSuggestion,
  followTopic,
  forgetReading,
  homeTopicSections,
  markRead,
  rankForYou,
  signalForDwell,
  suggestedTopics,
  topStories,
  unfollowTopic
} from '../dist-tests/features/island/newsRank.js';

const NOW = 1_765_190_000_000;
const H = 3_600_000;
const DAY = 24 * H;
let counter = 0;
const hex = (n) => n.toString(16).padStart(16, '0');
const story = (over = {}) => {
  counter += 1;
  const id = over.id ?? hex(counter);
  return { id, outletId: 'o1', outletName: 'Outlet', title: `Story ${id}`, summary: '', publishedMs: NOW - H, topic: 'world', local: false, clusterId: over.clusterId ?? id, imageId: null, ...over };
};
const state = (over = {}) => ({ ...freshNewsState(), ...over });
const w = (value, at = NOW) => ({ w: value, at });
const near = (actual, expected, digits = 3) =>
  assert.equal(Math.round(actual * 10 ** digits) / 10 ** digits, Math.round(expected * 10 ** digits) / 10 ** digits, `${actual} != ${expected}`);

// ------------------------------------------------------------------------------------------------ 6.1 decay

test('decayed halves every 14 days and handles junk', () => {
  assert.equal(decayed(w(0.45), NOW), 0.45);
  near(decayed(w(0.45, NOW - 14 * DAY), NOW), 0.225, 6);
  near(decayed(w(0.45, NOW - 28 * DAY), NOW), 0.1125, 6);
  near(decayed(w(-0.8, NOW - 14 * DAY), NOW), -0.4, 6);
  assert.equal(decayed(undefined, NOW), 0);
  assert.equal(decayed(null, NOW), 0);
  assert.equal(decayed({ w: Number.NaN, at: NOW }, NOW), 0);
  assert.equal(decayed(w(0.5, NOW + DAY), NOW), 0.5, 'a future stamp does not amplify');
});

// ------------------------------------------------------------------------------------------------ 6.2 signals

test('applySignal starts from the decayed value and stamps now', () => {
  const s = state({ topics: { tech: w(0.4, NOW - 14 * DAY) }, outlets: { o1: w(0.2, NOW - 14 * DAY) } });
  const next = applySignal(s, 'open', 'tech', 'o1', NOW);
  near(next.topics.tech.w, 0.32, 6);
  near(next.outlets.o1.w, 0.136, 6);
  assert.equal(next.topics.tech.at, NOW);
  assert.equal(next.outlets.o1.at, NOW);
  assert.equal(s.topics.tech.at, NOW - 14 * DAY, 'input not mutated');
});

test('signal deltas follow the table', () => {
  const run = (signal) => {
    const next = applySignal(state(), signal, 'space', 'o1', NOW);
    return [next.topics.space.w, next.outlets.o1.w];
  };
  const table = {
    open: [0.12, 0.036], bounce: [-0.06, -0.018], 'dwell-mid': [0.05, 0.015], 'dwell-long': [0.08, 0.024],
    'dwell-end': [0.08, 0.024], more: [0.3, 0.09], fewer: [-0.3, -0.09]
  };
  for (const [signal, [topic, outlet]] of Object.entries(table)) {
    const [t, o] = run(signal);
    near(t, topic, 9);
    near(o, outlet, 9);
  }
});

test('dwell buckets: bounce, nothing, mid, long', () => {
  assert.equal(signalForDwell(0), 'bounce');
  assert.equal(signalForDwell(7.9), 'bounce');
  assert.equal(signalForDwell(8), null);
  assert.equal(signalForDwell(44.9), null);
  assert.equal(signalForDwell(45), 'dwell-mid');
  assert.equal(signalForDwell(120), 'dwell-mid');
  assert.equal(signalForDwell(120.1), 'dwell-long');
  assert.equal(signalForDwell(10, 90), 'dwell-long');
  assert.equal(signalForDwell(3, 95), 'dwell-long');
  assert.equal(signalForDwell(Number.NaN), null);
});

test('weights clamp to [-1, 1] on write', () => {
  const high = applySignal(state({ topics: { tech: w(0.9) }, outlets: { o1: w(0.98) } }), 'more', 'tech', 'o1', NOW);
  assert.equal(high.topics.tech.w, 1);
  assert.equal(high.outlets.o1.w, 1);
  const low = applySignal(state({ topics: { tech: w(-0.9) } }), 'fewer', 'tech', 'o1', NOW);
  assert.equal(low.topics.tech.w, -1);
});

test('signals are ignored while learning is paused', () => {
  const s = state({ learning: false });
  assert.equal(applySignal(s, 'more', 'tech', 'o1', NOW), s);
});

test('"Fewer" on Sports moves -0.25 to -0.55', () => {
  const next = applySignal(state({ topics: { sports: w(-0.25) } }), 'fewer', 'sports', 'o1', NOW);
  near(next.topics.sports.w, -0.55, 9);
});

// ------------------------------------------------------------------------------------------------ 6.3 affinity and the worked numbers

test('affinity is bounded to [0.4, 2.0]', () => {
  const top = state({ followed: ['tech'], topics: { tech: w(1) }, outlets: { o1: w(1) } });
  assert.equal(affinity(top, 'tech', 'o1', NOW), 2);
  const bottom = state({ topics: { tech: w(-1) }, outlets: { o1: w(-1) } });
  assert.equal(affinity(bottom, 'tech', 'o1', NOW), 0.4);
  assert.equal(affinity(state(), 'tech', 'o1', NOW), 1);
});

function workedFeed() {
  const mk = (id, topic, outletId, ageH, others) => {
    const lead = story({ id, topic, outletId, publishedMs: NOW - ageH * H, clusterId: id });
    const rest = others.map((other, i) => story({ id: `${id.slice(0, 14)}${i + 1}0`, topic, outletId: other, publishedMs: NOW - ageH * H - (i + 1) * 60_000, clusterId: id }));
    return [lead, ...rest];
  };
  return [
    ...mk('aaaaaaaaaaaaaaaa', 'tech', 'sn', 2, ['x1', 'x2']),
    ...mk('bbbbbbbbbbbbbbbb', 'climate', 'nw', 1, ['y1', 'y2', 'y3']),
    ...mk('cccccccccccccccc', 'sports', 'sn2', 1, [])
  ];
}
const workedState = (over = {}) =>
  state({ followed: ['tech'], topics: { tech: w(0.45), climate: w(0.2), sports: w(-0.25) }, outlets: { sn: w(0.3), nw: w(0.1) }, ...over });

test('worked numbers (6.5): A 1.262, B 1.123, C 0.302', () => {
  const ranked = rankForYou(workedFeed(), workedState(), NOW);
  assert.deepEqual(ranked.map((r) => r.story.id), ['aaaaaaaaaaaaaaaa', 'bbbbbbbbbbbbbbbb', 'cccccccccccccccc']);
  near(ranked[0].score, 1.262);
  near(ranked[1].score, 1.123);
  near(ranked[2].score, 0.302);
  near(affinity(workedState(), 'tech', 'sn', NOW), 1.77, 6);
  near(affinity(workedState(), 'climate', 'nw', NOW), 1.19, 6);
  near(affinity(workedState(), 'sports', 'sn2', NOW), 0.8, 6);
});

test('worked numbers: after "Fewer" on Sports, C scores 0.211 and is not removed', () => {
  const s = workedState({ topics: { tech: w(0.45), climate: w(0.2), sports: w(-0.55) } });
  const ranked = rankForYou(workedFeed(), s, NOW);
  assert.equal(ranked.length, 3);
  near(ranked[2].score, 0.211);
  near(affinity(s, 'sports', 'sn2', NOW), 0.56, 6);
});

test('reasons: follow, read (effTopic >= 0.3), none', () => {
  const s = workedState({ topics: { tech: w(0.45), climate: w(0.3), sports: w(-0.25) } });
  const ranked = rankForYou(workedFeed(), s, NOW);
  assert.deepEqual(ranked[0].reason, { kind: 'follow', topic: 'tech' });
  assert.deepEqual(ranked[1].reason, { kind: 'read', topic: 'climate' });
  assert.equal(ranked[2].reason, null);
  assert.equal(rankForYou(workedFeed(), workedState(), NOW)[1].reason, null, 'climate 0.2 is below 0.3');
});

// ------------------------------------------------------------------------------------------------ 6.4 selection

test('the third story from one outlet is halved', () => {
  const stories = [
    story({ id: hex(1001), outletId: 'sn', topic: 'tech', publishedMs: NOW - 1 * H }),
    story({ id: hex(1002), outletId: 'sn', topic: 'science', publishedMs: NOW - 2 * H }),
    story({ id: hex(1003), outletId: 'sn', topic: 'space', publishedMs: NOW - 3 * H }),
    story({ id: hex(1004), outletId: 'o', topic: 'world', publishedMs: NOW - 4 * H })
  ];
  assert.deepEqual(rankForYou(stories, state(), NOW).map((r) => r.story.id), [hex(1001), hex(1002), hex(1004), hex(1003)]);
});

test('same-topic runs fade: 0.7, 0.5, 0.4', () => {
  const stories = [
    story({ id: hex(2001), outletId: 'a', topic: 'tech', publishedMs: NOW - 1 * H }),
    story({ id: hex(2002), outletId: 'b', topic: 'tech', publishedMs: NOW - 2 * H }),
    story({ id: hex(2003), outletId: 'c', topic: 'tech', publishedMs: NOW - 3 * H }),
    story({ id: hex(2004), outletId: 'd', topic: 'world', publishedMs: NOW - 4 * H })
  ];
  assert.deepEqual(rankForYou(stories, state(), NOW).map((r) => r.story.id), [hex(2001), hex(2004), hex(2002), hex(2003)]);
});

test('every 5th slot is an exploration pick marked "New for you"', () => {
  const stories = [];
  for (let i = 0; i < 7; i++) stories.push(story({ id: hex(3000 + i), outletId: `t${i}`, topic: 'tech', publishedMs: NOW - (1 + i * 0.2) * H }));
  const space = story({ id: hex(3100), outletId: 'sp', topic: 'space', publishedMs: NOW - 20 * H });
  stories.push(space);
  const s = state({ followed: ['tech'], topics: { tech: w(0.5) } });
  const ranked = rankForYou(stories, s, NOW);
  assert.equal(ranked[4].story.id, space.id);
  assert.deepEqual(ranked[4].reason, { kind: 'new' });
  assert.ok(ranked.filter((r, i) => i !== 4).every((r) => r.reason?.kind !== 'new'));
  assert.equal(ranked.length, 8);
});

test('exploration skips followed, muted and strongly-weighted topics', () => {
  const stories = [];
  for (let i = 0; i < 6; i++) stories.push(story({ id: hex(3200 + i), outletId: `t${i}`, topic: 'tech', publishedMs: NOW - (1 + i * 0.2) * H }));
  stories.push(story({ id: hex(3300), outletId: 'sp', topic: 'space', publishedMs: NOW - 20 * H }));
  const s = state({ followed: ['tech'], topics: { tech: w(0.5), space: w(0.2) } });
  const ranked = rankForYou(stories, s, NOW);
  assert.ok(ranked.every((r) => r.reason?.kind !== 'new'), 'space has |eff| 0.2, so it is not explorable');
});

test('output is deterministic, independent of input order, and capped at 30', () => {
  const stories = [];
  for (let i = 0; i < 40; i++) stories.push(story({ id: hex(4000 + i), outletId: `o${i % 9}`, topic: ['tech', 'science', 'space', 'world'][i % 4], publishedMs: NOW - ((i % 7) + 1) * H }));
  const s = state({ followed: ['tech'], topics: { science: w(0.2) } });
  const a = rankForYou(stories, s, NOW);
  const b = rankForYou([...stories].reverse(), s, NOW);
  assert.equal(a.length, 30);
  assert.deepEqual(a.map((r) => r.story.id), b.map((r) => r.story.id));
  assert.deepEqual(a.map((r) => r.story.id), rankForYou(stories, s, NOW).map((r) => r.story.id));
});

test('ties go to the newer story, then to the id', () => {
  const newer = story({ id: hex(5002), outletId: 'a', topic: 'tech', publishedMs: NOW - H });
  const older = story({ id: hex(5001), outletId: 'b', topic: 'science', publishedMs: NOW - H - 1 });
  // recency differs by an epsilon so base differs; force a true tie with identical times.
  const x = story({ id: hex(5011), outletId: 'a', topic: 'tech', publishedMs: NOW - H });
  const y = story({ id: hex(5010), outletId: 'b', topic: 'science', publishedMs: NOW - H });
  assert.equal(rankForYou([newer, older], state(), NOW)[0].story.id, newer.id);
  assert.equal(rankForYou([x, y], state(), NOW)[0].story.id, y.id);
});

test('hidden outlets, muted topics and local stories never appear in For you; shown clusters can be excluded', () => {
  const stories = [
    story({ id: hex(6001), outletId: 'hid', topic: 'tech' }),
    story({ id: hex(6002), outletId: 'a', topic: 'sports' }),
    story({ id: hex(6003), outletId: 'b', topic: 'world', local: true }),
    story({ id: hex(6004), outletId: 'c', topic: 'world' }),
    story({ id: hex(6005), outletId: 'd', topic: 'world' })
  ];
  const s = state({ hiddenOutlets: ['hid'], muted: ['sports'] });
  assert.deepEqual(rankForYou(stories, s, NOW).map((r) => r.story.id).sort(), [hex(6004), hex(6005)]);
  assert.deepEqual(rankForYou(stories, s, NOW, { excludeClusterIds: new Set([hex(6004)]) }).map((r) => r.story.id), [hex(6005)]);
  assert.equal(rankForYou(stories, s, NOW, { limit: 1 }).length, 1);
});

test('a cluster counts visible outlets only; hiding an outlet lowers pop and can change the lead', () => {
  const lead = story({ id: hex(7001), outletId: 'hid', topic: 'tech', clusterId: hex(7001), publishedMs: NOW - 2 * H });
  const other = story({ id: hex(7002), outletId: 'b', topic: 'tech', clusterId: hex(7001), publishedMs: NOW - 3 * H });
  const all = rankForYou([lead, other], state(), NOW);
  assert.equal(all[0].cluster.outletCount, 2);
  const hidden = rankForYou([lead, other], state({ hiddenOutlets: ['hid'] }), NOW);
  assert.equal(hidden[0].story.id, other.id);
  assert.equal(hidden[0].cluster.outletCount, 1);
});

// ------------------------------------------------------------------------------------------------ 6.6 top stories

test('Top stories ignore learned weights and follows, but honour hidden outlets and muted topics', () => {
  const stories = [
    story({ id: hex(8001), outletId: 'a', topic: 'sports', publishedMs: NOW - 1 * H }),
    story({ id: hex(8002), outletId: 'b', topic: 'tech', publishedMs: NOW - 1.5 * H }),
    story({ id: hex(8003), outletId: 'c', topic: 'world', publishedMs: NOW - 2 * H })
  ];
  const plain = topStories(stories, state(), NOW).map((t) => t.story.id);
  const loved = state({ followed: ['tech'], topics: { tech: w(1), sports: w(-1) }, outlets: { b: w(1), a: w(-1) } });
  assert.deepEqual(topStories(stories, loved, NOW).map((t) => t.story.id), plain);
  assert.deepEqual(plain, [hex(8001), hex(8002), hex(8003)]);
  assert.deepEqual(topStories(stories, state({ muted: ['sports'], hiddenOutlets: ['c'] }), NOW).map((t) => t.story.id), [hex(8002)]);
  assert.equal(topStories(stories, state(), NOW, 2).length, 2);
});

test('Top stories rank by base * (1 + 0.15 * (size - 1)); coverage breadth lifts a cluster', () => {
  const single = story({ id: hex(8101), outletId: 'a', publishedMs: NOW - 1 * H });
  const lead = story({ id: hex(8102), outletId: 'b', publishedMs: NOW - 3 * H, clusterId: hex(8102) });
  const rest = ['c', 'd', 'e'].map((o, i) => story({ id: hex(8103 + i), outletId: o, publishedMs: NOW - 3 * H - i, clusterId: hex(8102) }));
  const top = topStories([single, lead, ...rest], state(), NOW);
  assert.equal(top[0].story.id, lead.id);
  const base = Math.pow(0.5, 3 / 12) * (0.4 + 0.6);
  near(top[0].score, base * 1.45, 6);
});

// ------------------------------------------------------------------------------------------------ 6.8 suggestions

test('suggested topics use 0.35 on, 0.25 off (hysteresis), skip followed, muted and dismissed', () => {
  const at = (eff) => state({ topics: { space: w(eff) } });
  assert.deepEqual(suggestedTopics(at(0.34), NOW), []);
  assert.deepEqual(suggestedTopics(at(0.35), NOW), ['space']);
  assert.deepEqual(suggestedTopics(at(0.3), NOW), [], 'not yet suggested stays off');
  assert.deepEqual(suggestedTopics(at(0.3), NOW, ['space']), ['space'], 'already suggested stays on above 0.25');
  assert.deepEqual(suggestedTopics(at(0.25), NOW, ['space']), ['space']);
  assert.deepEqual(suggestedTopics(at(0.24), NOW, ['space']), []);
  assert.deepEqual(suggestedTopics(state({ topics: { space: w(0.9) }, followed: ['space'] }), NOW), []);
  assert.deepEqual(suggestedTopics(state({ topics: { space: w(0.9) }, muted: ['space'] }), NOW), []);
});

test('a dismissal hides the suggestion for 30 days; following clears it', () => {
  const base = state({ topics: { space: w(0.8) } });
  const dismissed = dismissSuggestion(base, 'space', NOW);
  assert.deepEqual(suggestedTopics(dismissed, NOW + 29 * DAY), []);
  assert.deepEqual(suggestedTopics({ ...dismissed, topics: { space: w(0.8, NOW + 30 * DAY) } }, NOW + 30 * DAY), ['space']);
  const followed = followTopic(dismissed, 'space');
  assert.deepEqual(followed.dismissed, []);
  assert.deepEqual(followed.followed, ['space']);
});

test('suggested topics decay: 0.8 fades below 0.35 after about 17 days', () => {
  const s = state({ topics: { space: w(0.8) } });
  assert.deepEqual(suggestedTopics(s, NOW + 16 * DAY), ['space']);
  assert.deepEqual(suggestedTopics(s, NOW + 18 * DAY), []);
});

// ------------------------------------------------------------------------------------------------ 6.9 home sections

test('home sections: followed first, then positive topics, then Tech/Science/World; muted never', () => {
  const topics = (s) => homeTopicSections([], s, NOW).map((x) => x.topic);
  assert.deepEqual(topics(state()), ['tech', 'science', 'world']);
  assert.deepEqual(topics(state({ followed: ['sports'], topics: { space: w(0.4), health: w(0.1) } })), ['sports', 'space', 'health']);
  assert.deepEqual(topics(state({ followed: ['sports', 'climate'], topics: { climate: w(0.6), sports: w(0.2), space: w(0.9) } })), ['climate', 'sports', 'space']);
  assert.deepEqual(topics(state({ muted: ['tech'] })), ['science', 'world', 'space']);
  assert.deepEqual(topics(state({ followed: ['space'], topics: { tech: w(-0.5) } })), ['space', 'tech', 'science']);
});

test('home sections hold 2 cluster leads by base, excluding shown clusters', () => {
  const stories = [
    story({ id: hex(9001), outletId: 'a', topic: 'tech', publishedMs: NOW - 5 * H }),
    story({ id: hex(9002), outletId: 'b', topic: 'tech', publishedMs: NOW - 1 * H }),
    story({ id: hex(9003), outletId: 'c', topic: 'tech', publishedMs: NOW - 2 * H })
  ];
  const [tech] = homeTopicSections(stories, state(), NOW);
  assert.deepEqual(tech.leads.map((l) => l.lead.id), [hex(9002), hex(9003)]);
  const [excluded] = homeTopicSections(stories, state(), NOW, { excludeClusterIds: new Set([hex(9002)]) });
  assert.deepEqual(excluded.leads.map((l) => l.lead.id), [hex(9003), hex(9001)]);
});

// ------------------------------------------------------------------------------------------------ 6.10 pause and forget

test('Forget clears learning data and keeps the explicit choices; the original is untouched', () => {
  const s = state({
    learning: false, topics: { tech: w(0.5) }, outlets: { sn: w(0.5) }, followed: ['tech'], muted: ['sports'], hiddenOutlets: ['nw'],
    dismissed: [{ topic: 'space', at: NOW }], read: [{ id: hex(1), at: NOW }], reader: { size: 'xl', width: 'wide' }
  });
  const forgotten = forgetReading(s);
  assert.deepEqual(forgotten.topics, {});
  assert.deepEqual(forgotten.outlets, {});
  assert.deepEqual(forgotten.read, []);
  assert.deepEqual(forgotten.dismissed, []);
  assert.deepEqual([forgotten.followed, forgotten.muted, forgotten.hiddenOutlets, forgotten.reader, forgotten.learning], [['tech'], ['sports'], ['nw'], { size: 'xl', width: 'wide' }, false]);
  assert.equal(s.topics.tech.w, 0.5);
});

test('paused learning still ranks with the stored weights', () => {
  const paused = workedState({ learning: false });
  near(rankForYou(workedFeed(), paused, NOW)[0].score, 1.262);
});

test('follow, unfollow and read marks', () => {
  const muted = state({ muted: ['tech'] });
  assert.deepEqual(followTopic(muted, 'tech').muted, []);
  assert.deepEqual(followTopic(muted, 'tech').followed, ['tech']);
  assert.deepEqual(followTopic(followTopic(state(), 'tech'), 'tech').followed, ['tech']);
  assert.deepEqual(unfollowTopic(state({ followed: ['tech', 'space'] }), 'tech').followed, ['space']);
  assert.equal(followTopic(state(), 'cooking').followed.length, 0);
  const once = markRead(state(), hex(5), NOW);
  const twice = markRead(once, hex(5), NOW + 1000);
  assert.deepEqual(twice.read, [{ id: hex(5), at: NOW + 1000 }]);
  assert.equal(markRead(state(), 'nothex', NOW).read.length, 0);
});
