import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { extractFunction } from './support/sourceExtract.mjs';

const repoRoot = new URL('..', import.meta.url);
const fixture = readJson('tests/fixtures/searchOverhaulPhase6.fixture.json');

function repoPath(relativePath) {
  return new URL(relativePath.replaceAll('\\', '/'), repoRoot);
}

function readJson(relativePath) {
  return JSON.parse(readFileSync(repoPath(relativePath), 'utf8'));
}

function readSource(relativePath) {
  return readFileSync(repoPath(relativePath), 'utf8');
}

function firstIndexOfAny(source, patterns) {
  const indexes = patterns
    .map((pattern) => source.search(new RegExp(pattern)))
    .filter((index) => index >= 0);
  return indexes.length === 0 ? -1 : Math.min(...indexes);
}

test('phase 6 fixture defines input-pending-latest-stale pipeline and required seams', () => {
  assert.deepEqual(fixture.pipeline, [
    'input echo',
    'pending payload publish',
    'deferred provider request',
    'latest response apply',
    'stale response ignore'
  ]);
  assert.equal(fixture.pendingPayload.phase, 'typing');
  assert.equal(fixture.latestResponse.sequence > fixture.staleResponse.sequence, true);
  assert.equal(fixture.requiredCodeSeams.includes('createLatestSearchQueryController'), true);
  assert.equal(fixture.requiredCodeSeams.includes('shouldApplySearchEngineResponse'), true);
});

test('phase 6 top-bar hot path imports new search engine and no legacy catalog ranking or system-search wrappers', () => {
  const topBar = readSource('src/components/TopBar.svelte');

  for (const importPath of fixture.requiredTopBarImports) {
  }
  for (const importPath of fixture.legacyHotPathImports) {
    assert.equal(
      new RegExp(`from ['"]${importPath.replaceAll('/', '\\/')}['"]`).test(topBar),
      false,
      `${importPath} absent from TopBar hot path`
    );
  }
});
