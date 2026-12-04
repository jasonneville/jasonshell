import assert from 'node:assert/strict';
import { test } from 'node:test';

import {
  DEFAULT_SETTINGS_PAGE,
  SETTINGS_GROUPS,
  SETTINGS_PAGES
} from '../dist-tests/features/settings/settingsPages.js';
import {
  SETTINGS_REGISTRY,
  searchSettings,
  settingsBreadcrumb
} from '../dist-tests/features/settings/settingsRegistry.js';

// Contract: docs/plans/settings-overhaul-contract.md section 2 (pages and registry).

const entry = (id, label, page = 'appearance', extra = {}) => ({ id, page, label, keywords: [], kind: 'field', ...extra });

test('groups and pages keep the contract order and labels', () => {
  assert.deepEqual(SETTINGS_GROUPS.map((group) => [group.id, group.label]), [
    ['personalize', 'Personalize'],
    ['input', 'Input'],
    ['search-automation', 'Search & automation'],
    ['system', 'System']
  ]);
  assert.deepEqual(SETTINGS_PAGES.map((page) => [page.id, page.group, page.label]), [
    ['welcome', 'personalize', 'Get started'],
    ['appearance', 'personalize', 'Appearance'],
    ['bars-clock', 'personalize', 'Bars & clock'],
    ['shortcuts', 'input', 'Shortcuts'],
    ['speech', 'input', 'Speech'],
    ['search', 'search-automation', 'Search'],
    ['automation', 'search-automation', 'Automation'],
    ['updates-power', 'system', 'Updates & power'],
    ['advanced', 'system', 'Advanced']
  ]);
  for (const page of SETTINGS_PAGES) assert.ok(typeof page.icon === 'string' && page.icon.length > 0, `${page.id} has an icon`);
  assert.equal(DEFAULT_SETTINGS_PAGE, 'appearance');
});

test('breadcrumb is Group, Page, Label joined with U+203A', () => {
  assert.equal(
    settingsBreadcrumb(entry('x.y', 'Clipboard history', 'search')),
    'Search & automation › Search › Clipboard history'
  );
  assert.equal(settingsBreadcrumb(entry('x.z', 'Theme', 'appearance')), 'Personalize › Appearance › Theme');
  assert.equal(settingsBreadcrumb(entry('x.u', 'Updates', 'updates-power')), 'System › Updates & power › Updates');
});

test('empty and whitespace queries return nothing', () => {
  assert.deepEqual(searchSettings(''), []);
  assert.deepEqual(searchSettings('   \t '), []);
});

test('search is case-insensitive and finds the real registry entries', () => {
  const lower = searchSettings('clipboard history').map((result) => result.entry.id);
  const upper = searchSettings('CLIPBOARD History').map((result) => result.entry.id);
  assert.deepEqual(upper, lower);
  const top = searchSettings('clipboard')[0];
  assert.equal(top.entry.label, 'Clipboard history');
  assert.equal(top.breadcrumb, 'Search & automation › Search › Clipboard history');
  assert.equal(typeof top.score, 'number');
});

test('every whitespace-separated term must match label, keyword, page label or group label', () => {
  const entries = [
    entry('a.one', 'Accent colors', 'appearance', { keywords: ['hue'] }),
    entry('a.two', 'Accent size', 'bars-clock'),
    entry('a.three', 'Accent mode', 'shortcuts', { keywords: ['dark'] })
  ];
  assert.deepEqual(searchSettings('accent hue', entries).map((r) => r.entry.id), ['a.one']);
  assert.deepEqual(searchSettings('hue accent', entries).map((r) => r.entry.id), ['a.one']);
  assert.deepEqual(searchSettings('accent nomatch', entries), []);
  // page label term
  assert.deepEqual(searchSettings('accent bars', entries).map((r) => r.entry.id), ['a.two']);
  // group label term ("Personalize" owns appearance and bars-clock; "Input" owns shortcuts)
  assert.deepEqual(searchSettings('accent personalize', entries).map((r) => r.entry.id).sort(), ['a.one', 'a.two']);
  assert.deepEqual(searchSettings('accent input', entries).map((r) => r.entry.id), ['a.three']);
});

test('ranking: exact label, label prefix, word prefix, substring, then keyword or page match', () => {
  const entries = [
    entry('r.keyword', 'Hue shift', 'bars-clock', { keywords: ['color'] }),
    entry('r.substring', 'Decolorize', 'bars-clock'),
    entry('r.word', 'Accent color', 'bars-clock'),
    entry('r.prefix', 'Colors everywhere', 'bars-clock'),
    entry('r.exact', 'Color', 'bars-clock')
  ];
  assert.deepEqual(
    searchSettings('color', entries).map((result) => result.entry.id),
    ['r.exact', 'r.prefix', 'r.word', 'r.substring', 'r.keyword']
  );
});

test('equal rank keeps registry order', () => {
  const entries = [
    entry('t.b', 'Zoom level'),
    entry('t.a', 'Zoom speed'),
    entry('t.c', 'Zoom origin')
  ];
  assert.deepEqual(searchSettings('zoom', entries).map((r) => r.entry.id), ['t.b', 't.a', 't.c']);
});

test('results are capped at 50', () => {
  const entries = Array.from({ length: 60 }, (_, index) => entry(`cap.n${index}`, `Item ${index}`));
  const results = searchSettings('item', entries);
  assert.equal(results.length, 50);
  assert.deepEqual(results.map((r) => r.entry.id), entries.slice(0, 50).map((e) => e.id));
});

test('registry invariants', () => {
  const pageIds = new Set(SETTINGS_PAGES.map((page) => page.id));
  const ids = SETTINGS_REGISTRY.map((item) => item.id);
  assert.equal(new Set(ids).size, ids.length, 'ids are unique');
  for (const item of SETTINGS_REGISTRY) {
    assert.match(item.id, /^[a-z0-9]+(?:-[a-z0-9]+)*(?:\.[a-z0-9]+(?:-[a-z0-9]+)*)*$/, `${item.id} is kebab-case`);
    assert.ok(pageIds.has(item.page), `${item.id} page ${item.page} exists`);
    assert.ok(item.label.length > 0, `${item.id} has a label`);
    assert.ok(Array.isArray(item.keywords), `${item.id} keywords is an array`);
    assert.ok(['toggle', 'select', 'action', 'field', 'custom'].includes(item.kind), `${item.id} kind`);
    if (item.inline) {
      assert.ok(item.kind === 'toggle' || item.kind === 'select', `${item.id} inline only on toggle/select`);
      assert.equal(item.inline.control, item.kind, `${item.id} inline control matches kind`);
      assert.ok(item.inline.key.length > 0, `${item.id} inline key`);
    }
  }
  for (const page of SETTINGS_PAGES) {
    assert.ok(SETTINGS_REGISTRY.some((item) => item.page === page.id), `${page.id} has at least one entry`);
  }
});

test('registry contains Clipboard history (inline toggle) and Web search engine (select) on the Search page', () => {
  const clipboard = SETTINGS_REGISTRY.find((item) => item.label === 'Clipboard history');
  assert.ok(clipboard, 'Clipboard history entry');
  assert.equal(clipboard.id, 'search.clipboard-history');
  assert.equal(clipboard.page, 'search');
  assert.equal(clipboard.kind, 'toggle');
  assert.equal(clipboard.inline?.control, 'toggle');

  const engine = SETTINGS_REGISTRY.find((item) => item.label === 'Web search engine');
  assert.ok(engine, 'Web search engine entry');
  assert.equal(engine.page, 'search');
  assert.equal(engine.kind, 'select');
});
