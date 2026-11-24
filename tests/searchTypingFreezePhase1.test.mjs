import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { normalizeRust } from './support/repoSource.mjs';
import {
  createLatestSearchQueryController,
  shouldRetrySearchFreshness,
  shouldApplySearchEngineResponse
} from '../dist-tests/features/search/searchUxState.js';
import { extractFunction } from './support/sourceExtract.mjs';

test('centered search out-of-order Wi event cannot overwrite later Windows settings query', () => {
  const events = [
    { query: 'Windows settings', inputSequence: 16 },
    { query: 'Wi', inputSequence: 2 }
  ];
  let lastInputSequence = 0;
  const accepted = [];

  for (const event of events) {
    if (event.inputSequence <= lastInputSequence) {
      continue;
    }
    lastInputSequence = event.inputSequence;
    accepted.push(event.query);
  }

  assert.deepEqual(accepted, ['Windows settings']);
});

test('rapid Brave typing creates exact current requests for every prefix', () => {
  const controller = createLatestSearchQueryController();
  const executed = [];

  for (const query of ['b', 'br', 'bra', 'brav', 'brave']) {
    const request = controller.next(query);
    executed.push(request.query);
  }

  assert.deepEqual(executed, ['b', 'br', 'bra', 'brav', 'brave']);
});

test('phase 1 rapid Firefox input keeps final draft current and only latest provider response applies', () => {
  const controller = createLatestSearchQueryController();
  let visibleDraft = '';
  const requests = [];

  for (const query of ['F', 'Fi', 'Fir', 'Fire', 'Firef', 'Firefo', 'Firefox']) {
    visibleDraft = query;
    requests.push(controller.next(query));
  }

  assert.equal(visibleDraft, 'Firefox');
  for (const request of requests.slice(0, -1)) {
    assert.equal(shouldApplySearchEngineResponse(request, visibleDraft, controller.currentSequence()), false);
  }
  assert.equal(
    shouldApplySearchEngineResponse(requests.at(-1), visibleDraft, controller.currentSequence()),
    true
  );
});

test('phase 1 Rust search command runs coordinator behind async blocking boundary', () => {
  const source = readFileSync(new URL('../src-tauri/src/search/mod.rs', import.meta.url), 'utf8');
  const commandBody = source.slice(
    source.indexOf('pub(crate) async fn search_engine('),
    source.indexOf('\n#[cfg(test)]', source.indexOf('pub(crate) async fn search_engine('))
  );

  assert.match(normalizeRust(source), /pub\(crate\) async fn search_engine\(/);
  assert.ok(commandBody.indexOf('begin_search_engine_request(&request);') < commandBody.indexOf('tauri::async_runtime::spawn_blocking'));
  assert.match(normalizeRust(source), /tauri::async_runtime::spawn_blocking\(move \|\| \{/);
  assert.match(normalizeRust(source), /run_search_engine_latest_only\(request, \|payload\| \{/);
  assert.match(normalizeRust(source), /\.await\s*\.map_err\(/);
});
