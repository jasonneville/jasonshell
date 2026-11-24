import { control } from './support/svelteControls.mjs';
import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  createLatestSearchQueryController,
  clearLatestSearchQuery
} from '../dist-tests/features/search/searchUxState.js';
import { extractFunction, readSource } from './support/sourceExtract.mjs';

test('clearing advances latest search sequence so stale provider response is rejected', () => {
  const controller = createLatestSearchQueryController();
  const oldRequest = controller.next('firefox');
  const clearRequest = clearLatestSearchQuery(controller);

  assert.equal(clearRequest.query, '');
  assert.equal(clearRequest.sequence, oldRequest.sequence + 1);
  assert.equal(controller.shouldApply(oldRequest, ''), false);
  assert.equal(controller.shouldApply(clearRequest, ''), true);
});

test('centered clear emits empty query with newer input sequence and keeps focus', () => {
  const source = readSource('../src/components/SearchPanelSurface.svelte');
  const clearSearch = extractFunction(source, 'clearCenteredSearch');

  assert.match(clearSearch, /optimisticQueryDraft = '';/);
  assert.match(clearSearch, /queueQueryEmit\(''\)/);
  assert.match(clearSearch, /await tick\(\)/);
  assert.match(clearSearch, /queryInput\?\.focus\(\{ preventScroll: true \}\)/);
  assert.doesNotMatch(clearSearch, /searchEngine\(|publishSearchPanel\(|getSearchPanelPayload\(/);
});
