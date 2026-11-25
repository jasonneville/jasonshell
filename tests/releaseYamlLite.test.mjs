import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import * as yamlLite from '../scripts/release/yamlLite.mjs';

// Tier 3 item 5: no YAML dependency may be added, so the release workflow tests parse workflows with a strict
// in-repo subset parser. This file pins the subset so a parser bug cannot silently weaken the workflow checks.
const repo = (path) => fileURLToPath(new URL(`../${path}`, import.meta.url));

test('parses the real Windows CI workflow into typed structure', () => {
  const doc = yamlLite.parse(readFileSync(repo('.github/workflows/windows-ci.yml'), 'utf8'));
  assert.equal(doc.name, 'Windows CI');
  assert.deepEqual(doc.on.push.branches, ['master']);
  assert.ok(Object.hasOwn(doc.on, 'pull_request'), 'empty mapping value keeps its key');
  assert.equal(doc.on.pull_request, null);
  assert.deepEqual(doc.permissions, { contents: 'read' });
  assert.equal(doc.env.RUST_TOOLCHAIN, '1.97.1', 'dotted versions stay strings');
  assert.equal(doc.jobs.check['timeout-minutes'], 20, 'integers are numbers');
  assert.equal(doc.jobs.check['runs-on'], 'windows-latest');
  assert.equal(doc.jobs.audit['continue-on-error'], true, 'booleans are booleans');
  assert.equal(doc.concurrency['cancel-in-progress'], "${{ github.ref != 'refs/heads/master' }}");
  const lint = doc.jobs.check.steps.find((step) => step.run === 'npm run check');
  assert.ok(lint, 'sequence of mappings and bare run steps');
  const toolchain = doc.jobs.clippy.steps.find((step) => step.uses === 'dtolnay/rust-toolchain@master');
  assert.deepEqual(toolchain.with, { toolchain: '${{ env.RUST_TOOLCHAIN }}', components: 'clippy' });
});

test('block scalars, comments, quoting and nesting', () => {
  const doc = yamlLite.parse([
    '# top comment',
    'on:',
    '  workflow_dispatch:',
    '  push:',
    '    tags:',
    "      - 'v*'  # trailing comment",
    'jobs:',
    '  build:',
    '    steps:',
    '      - name: Multi',
    '        run: |',
    '          line one',
    '          line two: with colon',
    '',
    '          after blank',
    '      - uses: actions/checkout@v4',
    '        with:',
    '          persist-credentials: false',
    '          ref: "refs/tags/v1"',
    '      - run: echo "# not a comment"',
    '',
  ].join('\n'));
  assert.equal(doc.on.workflow_dispatch, null);
  assert.deepEqual(doc.on.push.tags, ['v*']);
  const [multi, checkout, echo] = doc.jobs.build.steps;
  assert.equal(multi.run, 'line one\nline two: with colon\n\nafter blank\n');
  assert.equal(checkout.with['persist-credentials'], false);
  assert.equal(checkout.with.ref, 'refs/tags/v1');
  assert.equal(echo.run, 'echo "# not a comment"');
});

test('CRLF input parses like LF input', () => {
  assert.deepEqual(yamlLite.parse('a:\r\n  - 1\r\n  - two\r\n'), { a: [1, 'two'] });
});

test('rejects YAML features outside the strict subset instead of guessing', () => {
  const rejected = {
    tab_indent: 'a:\n\tb: 1\n',
    anchor: 'a: &x 1\nb: *x\n',
    tag: 'a: !!str 1\n',
    flow_sequence: 'a: [1, 2]\n',
    flow_mapping: 'a: {b: 1}\n',
    duplicate_key: 'a: 1\na: 2\n',
    second_document: 'a: 1\n---\nb: 2\n',
    bad_dedent: 'a:\n    b: 1\n  c: 2\n',
    unterminated_quote: 'a: "open\n',
    merge_key: 'a: 1\n<<: *a\n',
  };
  for (const [name, text] of Object.entries(rejected)) {
    assert.throws(() => yamlLite.parse(text), (error) => error instanceof Error && error.name === 'YamlLiteError', name);
  }
});

test('empty flow collections are the only flow syntax accepted', () => {
  assert.deepEqual(yamlLite.parse('a: []\nb: {}\n'), { a: [], b: {} });
});
