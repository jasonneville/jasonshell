// News text helpers: age, reasons, aria names, pill glance.
import assert from 'node:assert/strict';
import test from 'node:test';
import {
  ageText,
  clusterAriaName,
  coverageAriaName,
  coverageChipText,
  coverageTitle,
  menuAriaName,
  newsGlanceSay,
  newsGlanceText,
  newsPillAriaLabel,
  offlineBannerText,
  parseNewsGlance,
  reasonText,
  rowAriaName,
  sectionHeadingName,
  storiesTodayText,
  updatedText
} from '../dist-tests/features/island/newsFormat.js';

const NOW = 1_765_190_000_000;
const MIN = 60_000;
const H = 60 * MIN;

test('ageText buckets', () => {
  assert.equal(ageText(NOW - 30_000, NOW), 'just now');
  assert.equal(ageText(NOW + 5 * MIN, NOW), 'just now');
  assert.equal(ageText(NOW - 5 * MIN, NOW), '5 min ago');
  assert.equal(ageText(NOW - 59 * MIN - 59_000, NOW), '59 min ago');
  assert.equal(ageText(NOW - 2 * H, NOW), '2 h ago');
  assert.equal(ageText(NOW - 23 * H - 59 * MIN, NOW), '23 h ago');
  assert.equal(ageText(NOW - 48 * H, NOW), '2 d ago');
  assert.equal(ageText(Number.NaN, NOW), 'just now');
});

test('reasonText', () => {
  assert.equal(reasonText({ kind: 'new' }), 'New for you');
  assert.equal(reasonText({ kind: 'follow', topic: 'tech' }), 'You follow Tech');
  assert.equal(reasonText({ kind: 'read', topic: 'space' }), 'Because you read Space');
  assert.equal(reasonText(null), '');
  assert.equal(reasonText({ kind: 'read', topic: 'cooking' }), '');
});

test('row, menu, cluster, heading and chip names', () => {
  const story = { title: 'Rocket lands.', outletName: 'Northwind Daily', publishedMs: NOW - 2 * H };
  assert.equal(rowAriaName(story, NOW), 'Rocket lands. Northwind Daily, 2 h ago');
  assert.equal(rowAriaName({ ...story, title: 'Rocket lands' }, NOW, true), 'Rocket lands. Northwind Daily, 2 h ago. Read');
  assert.equal(menuAriaName('Rocket lands'), 'More options for: Rocket lands');
  assert.equal(clusterAriaName('Rocket lands'), 'Story: Rocket lands');
  assert.equal(sectionHeadingName('Tech'), 'Tech, see all');
  assert.equal(coverageChipText(3), '+2');
  assert.equal(coverageChipText(1), '');
  assert.equal(coverageChipText(0), '');
  assert.equal(coverageAriaName(3), 'Full coverage: 3 sources');
  assert.equal(coverageAriaName(1), 'Full coverage: 1 source');
  assert.equal(coverageTitle(4), 'Full coverage · 4 sources');
  assert.equal(storiesTodayText(1), '1 story today');
  assert.equal(storiesTodayText(4), '4 stories today');
  assert.equal(storiesTodayText(Number.NaN), '0 stories today');
});

test('updated and offline text are free of NaN and undefined', () => {
  for (const text of [updatedText(NOW), offlineBannerText(NOW), updatedText(Number.NaN), offlineBannerText(Number.NaN)]) {
    assert.ok(!/NaN|undefined/.test(text), text);
  }
  assert.match(updatedText(NOW, 'en-US'), /^Updated \d{1,2}:\d{2}/);
  assert.match(offlineBannerText(NOW, 'en-US'), /^You're offline\. Showing stories saved at \d{1,2}:\d{2}/);
  assert.equal(updatedText(0), '');
  assert.equal(offlineBannerText(Number.NaN), "You're offline. Showing saved stories.");
});

test('pill glance: headline or Top stories, never fetched', () => {
  const glance = parseNewsGlance({ headline: ' Rocket lands ', outlet: 'Northwind Daily' });
  assert.deepEqual(glance, { headline: 'Rocket lands', outlet: 'Northwind Daily' });
  for (const bad of [null, undefined, 3, [], {}, { headline: '' }, { headline: '   ' }, { headline: 4 }]) assert.equal(parseNewsGlance(bad), null);
  assert.equal(newsGlanceSay(glance), 'Rocket lands');
  assert.equal(newsGlanceSay(null), 'Top stories');
  assert.deepEqual(newsGlanceText(null), { main: 'Top stories', secondary: '', prefix: '', short: '' });
  assert.equal(newsGlanceText(glance).main, 'Rocket lands');
  assert.equal(newsPillAriaLabel(glance), 'News, 3 of 3: Rocket lands. Opens the island hub.');
  assert.equal(newsPillAriaLabel(null), 'News, 3 of 3: Top stories. Opens the island hub.');
  assert.equal(newsPillAriaLabel(glance, 3, 3, 'CPU high'), 'News, 3 of 3: Rocket lands. Alert: CPU high. Opens the island hub.');
});
