// src/ipc/surfaceVisuals.ts names the closing-motion and backdrop contract before its native half is
// generated. Each fallback literal must go as soon as the generated inventory has the name: this test
// then fails and says which. Until then every fallback is listed here. TypeScript AST, no text matching.
import assert from 'node:assert/strict';
import test from 'node:test';
import ts from 'typescript';
import { COMMAND_NAMES, EVENTS } from '../dist-tests/ipc/bindings.js';
import { readRepoFile } from './support/repoSource.mjs';

const CONTRACT = {
  surfaceClosing: 'surface:closing',
  surfaceClosingCancelled: 'surface:closing-cancelled',
  surfaceShown: 'surface:shown',
  backdropChanged: 'backdrop:changed',
  surfaceClosedAck: 'surface_closed_ack',
  getBackdropStatus: 'get_backdrop_status'
};
const generated = { ...EVENTS, ...COMMAND_NAMES };

function fallbacks() {
  const file = ts.createSourceFile('surfaceVisuals.ts', readRepoFile('src/ipc/surfaceVisuals.ts'), ts.ScriptTarget.Latest, true);
  const found = {};
  (function visit(node) {
    if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.QuestionQuestionToken) {
      assert.ok(ts.isPropertyAccessExpression(node.left) && ts.isStringLiteral(node.right), node.getText());
      found[node.left.name.text] = node.right.text;
    }
    ts.forEachChild(node, visit);
  })(file);
  return found;
}

test('a fallback literal exists only while the generated inventory lacks its name', () => {
  const stale = Object.keys(fallbacks()).filter((key) => key in generated);
  assert.deepEqual(stale, [], 'now generated: use the generated name and delete the fallback in src/ipc/surfaceVisuals.ts');
});

test('fallbacks and generated names agree with the contract', () => {
  const pending = Object.fromEntries(Object.entries(CONTRACT).filter(([key]) => !(key in generated)));
  assert.deepEqual(fallbacks(), pending);
  for (const [key, name] of Object.entries(CONTRACT)) if (key in generated) assert.equal(generated[key], name);
});
