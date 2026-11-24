// Static analysis (TypeScript compiler API) that counts "text assertions" in the Node test files:
// assertions whose subject is derived from reading a repository source/doc file and whose check is
// textual (assert.match/doesNotMatch, assert.ok(x.includes(..)), regex.test(x), ...).
// Used by the ratchet test (tests/textAssertionRatchet.test.mjs), scripts/text-ratchet.mjs and the ledger
// generator. It is an approximation: it tracks taint through variables, destructuring, call results and
// local helper functions, and treats JSON.parse as a sanitiser (structured parsing is allowed).
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import ts from 'typescript';

export const REPO_ROOT = fileURLToPath(new URL('../../', import.meta.url));
const TESTS_DIR = join(REPO_ROOT, 'tests');

const READ_FNS = new Set(['readFileSync', 'readFile']);
const TEXT_PREDICATES = new Set(['includes', 'test', 'match', 'matchAll', 'startsWith', 'endsWith', 'indexOf', 'search', 'split', 'exec']);
const REGEX_ASSERTS = new Set(['match', 'doesNotMatch']);
const GENERIC_ASSERTS = new Set(['ok', 'equal', 'notEqual', 'strictEqual', 'notStrictEqual', 'deepEqual', 'deepStrictEqual', 'notDeepStrictEqual']);
const SANITISERS = new Set(['parse']); // JSON.parse(...)
const TMP_HINT = /tmpdir|mkdtemp|os\.tmp|tmpDir|tempDir|tempRoot|scratch/i;

/** Names exported by tests/support/*.mjs that read repository files (resolved once, lazily). */
let supportReaders = null;
function loadSupportReaders() {
  if (supportReaders) return supportReaders;
  supportReaders = new Set();
  const dir = join(TESTS_DIR, 'support');
  for (const name of readdirSync(dir).filter((f) => f.endsWith('.mjs'))) {
    const text = readFileSync(join(dir, name), 'utf8');
    const sf = ts.createSourceFile(name, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.JS);
    const fns = new Map();
    ts.forEachChild(sf, (node) => {
      if (ts.isFunctionDeclaration(node) && node.name) fns.set(node.name.text, node);
    });
    const reads = (node, seen = new Set()) => {
      let found = false;
      const visit = (n) => {
        if (found) return;
        if (ts.isCallExpression(n)) {
          const callee = n.expression;
          const id = ts.isIdentifier(callee) ? callee.text : ts.isPropertyAccessExpression(callee) ? callee.name.text : '';
          if (READ_FNS.has(id)) { found = true; return; }
          if (fns.has(id) && !seen.has(id)) { seen.add(id); if (reads(fns.get(id), seen)) { found = true; return; } }
        }
        ts.forEachChild(n, visit);
      };
      visit(node);
      return found;
    };
    for (const [fname, node] of fns) {
      const exported = node.modifiers?.some((m) => m.kind === ts.SyntaxKind.ExportKeyword);
      if (exported && reads(node)) supportReaders.add(fname);
    }
  }
  return supportReaders;
}

function calleeName(call) {
  const c = call.expression;
  if (ts.isIdentifier(c)) return c.text;
  if (ts.isPropertyAccessExpression(c)) return c.name.text;
  return '';
}

/** Analyse one test file's text; returns { count, kinds }. */
export function analyseSource(fileName, text) {
  const sf = ts.createSourceFile(fileName, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.JS);
  const readers = new Set([...READ_FNS, ...loadSupportReaders()]);
  // import aliases of support readers: `import { readRepoFile as source }`
  ts.forEachChild(sf, (node) => {
    if (ts.isImportDeclaration(node) && node.importClause?.namedBindings && ts.isNamedImports(node.importClause.namedBindings)) {
      for (const el of node.importClause.namedBindings.elements) {
        const imported = (el.propertyName ?? el.name).text;
        if (readers.has(imported)) readers.add(el.name.text);
      }
    }
  });

  // name -> initializer expressions (any scope); function name -> declaration node
  const inits = new Map();
  const funcs = new Map();
  const collect = (node) => {
    if (ts.isVariableDeclaration(node) && node.initializer) {
      if (ts.isIdentifier(node.name)) push(inits, node.name.text, node.initializer);
      else for (const n of bindingNames(node.name)) push(inits, n, node.initializer);
      if (ts.isIdentifier(node.name) && (ts.isArrowFunction(node.initializer) || ts.isFunctionExpression(node.initializer))) funcs.set(node.name.text, node.initializer);
    }
    if (ts.isFunctionDeclaration(node) && node.name) funcs.set(node.name.text, node);
    ts.forEachChild(node, collect);
  };
  collect(sf);

  const tainted = new Set(); // identifier names
  const taintedFns = new Set(); // functions returning tainted text
  const assertHelpers = new Map(); // fn name -> bool (wraps a text assertion on a param)

  const isTmpPath = (expr, depth = 0) => {
    if (depth > 4) return false;
    if (TMP_HINT.test(expr.getText(sf))) return true;
    let hit = false;
    const visit = (n) => {
      if (hit) return;
      if (ts.isIdentifier(n)) {
        for (const init of inits.get(n.text) ?? []) if (isTmpPath(init, depth + 1)) { hit = true; return; }
      }
      ts.forEachChild(n, visit);
    };
    visit(expr);
    return hit;
  };

  const exprTainted = (n) => {
    if (!n) return false;
    if (ts.isIdentifier(n)) return tainted.has(n.text);
    if (ts.isCallExpression(n)) {
      const name = calleeName(n);
      if (ts.isPropertyAccessExpression(n.expression) && ts.isIdentifier(n.expression.expression) && n.expression.expression.text === 'JSON' && SANITISERS.has(name)) return false;
      if (readers.has(name)) {
        if (n.arguments.length && n.arguments.some((a) => isTmpPath(a))) return false;
        return true;
      }
      if (taintedFns.has(name) && !ts.isPropertyAccessExpression(n.expression)) return true;
      if (ts.isPropertyAccessExpression(n.expression) && exprTainted(n.expression.expression)) return true;
      return n.arguments.some(exprTainted);
    }
    let any = false;
    ts.forEachChild(n, (c) => { if (!any && exprTainted(c)) any = true; });
    return any;
  };

  // Fixpoint over variable taint + helper functions.
  for (let round = 0; round < 8; round += 1) {
    let changed = false;
    for (const [name, list] of inits) {
      if (tainted.has(name)) continue;
      if (funcs.get(name) && list.some((i) => i === funcs.get(name))) continue; // function value, handled below
      if (list.some(exprTainted)) { tainted.add(name); changed = true; }
    }
    for (const [name, fn] of funcs) {
      if (taintedFns.has(name)) continue;
      if (returnsTainted(fn)) { taintedFns.add(name); changed = true; }
    }
    if (!changed) break;
  }

  function returnsTainted(fn) {
    const body = fn.body;
    if (!body) return false;
    if (!ts.isBlock(body)) return exprTainted(body);
    let hit = false;
    const visit = (n) => {
      if (hit) return;
      if (ts.isReturnStatement(n) && n.expression && exprTainted(n.expression)) { hit = true; return; }
      if (n !== body && (ts.isFunctionDeclaration(n) || ts.isArrowFunction(n) || ts.isFunctionExpression(n))) return;
      ts.forEachChild(n, visit);
    };
    visit(body);
    return hit;
  }

  const isAssertCall = (call) => ts.isPropertyAccessExpression(call.expression)
    && ((ts.isIdentifier(call.expression.expression) && call.expression.expression.text === 'assert')
      || (ts.isPropertyAccessExpression(call.expression.expression) && call.expression.expression.name.text === 'strict'));

  const hasTextPredicate = (n) => {
    let hit = false;
    const visit = (c) => {
      if (hit) return;
      if (ts.isCallExpression(c) && ts.isPropertyAccessExpression(c.expression) && TEXT_PREDICATES.has(c.expression.name.text)) { hit = true; return; }
      if (ts.isCallExpression(c) && calleeName(c) === 'countOf') { hit = true; return; }
      ts.forEachChild(c, visit);
    };
    visit(n);
    return hit;
  };

  // Local assertion helpers: functions whose body has a text assertion over one of their parameters.
  const paramTextAssert = (fn) => {
    const params = new Set(fn.parameters.map((p) => (ts.isIdentifier(p.name) ? p.name.text : '')));
    let hit = false;
    const visit = (n) => {
      if (hit) return;
      if (ts.isCallExpression(n) && isAssertCall(n)) {
        const m = calleeName(n);
        const refsParam = (e) => { let r = false; const v = (c) => { if (r) return; if (ts.isIdentifier(c) && params.has(c.text)) r = true; else ts.forEachChild(c, v); }; v(e); return r; };
        if (REGEX_ASSERTS.has(m) && n.arguments[0] && refsParam(n.arguments[0])) hit = true;
        else if (GENERIC_ASSERTS.has(m) && n.arguments.some((a) => refsParam(a) && hasTextPredicate(a))) hit = true;
      }
      ts.forEachChild(n, visit);
    };
    if (fn.body) visit(fn.body);
    return hit;
  };
  for (const [name, fn] of funcs) assertHelpers.set(name, paramTextAssert(fn));

  let count = 0;
  const kinds = { match: 0, doesNotMatch: 0, includes: 0, regexTest: 0, helper: 0 };
  const visitAll = (n) => {
    if (ts.isCallExpression(n)) {
      const name = calleeName(n);
      if (isAssertCall(n)) {
        if (REGEX_ASSERTS.has(name) && n.arguments[0] && exprTainted(n.arguments[0])) {
          count += 1; kinds[name] += 1;
        } else if (GENERIC_ASSERTS.has(name) && n.arguments.some((a) => exprTainted(a) && hasTextPredicate(a))) {
          count += 1;
          const txt = n.arguments.map((a) => a.getText(sf)).join(' ');
          if (/\.test\(/.test(txt)) kinds.regexTest += 1; else kinds.includes += 1;
        }
      } else if (!ts.isPropertyAccessExpression(n.expression) && assertHelpers.get(name) && n.arguments.some(exprTainted)) {
        count += 1; kinds.helper += 1;
      }
    }
    ts.forEachChild(n, visitAll);
  };
  visitAll(sf);

  const readsSource = tainted.size > 0 || taintedFns.size > 0;
  return { count, kinds, readsSource };
}

function push(map, key, value) {
  if (!map.has(key)) map.set(key, []);
  map.get(key).push(value);
}

function bindingNames(name) {
  const out = [];
  const visit = (n) => {
    if (ts.isIdentifier(n)) out.push(n.text);
    else if (ts.isBindingElement(n)) visit(n.name);
    else if (ts.isObjectBindingPattern(n) || ts.isArrayBindingPattern(n)) n.elements.forEach(visit);
  };
  visit(name);
  return out;
}

export function listTestFiles() {
  return readdirSync(TESTS_DIR).filter((f) => f.endsWith('.test.mjs')).sort();
}

/** Analyse every tests/*.test.mjs; returns { files: {name: {count,...}}, total }. */
export function analyseAll() {
  const files = {};
  let total = 0;
  for (const name of listTestFiles()) {
    const text = readFileSync(join(TESTS_DIR, name), 'utf8');
    const result = analyseSource(name, text);
    files[name] = { count: result.count, kinds: result.kinds };
    total += result.count;
  }
  return { files, total };
}

export function countTests(text) {
  return (text.match(/^\s*(?:test|it)(?:\.\w+)?\(/gm) ?? []).length;
}

export { relative };
