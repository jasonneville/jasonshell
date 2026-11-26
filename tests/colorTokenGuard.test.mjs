import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import postcss from 'postcss';

// Lane B (VIS-11, VIS-27, VIS-44) contract. Raw color literals live only in the theme engine; surfaces read
// --js-* tokens. Ratchet: ALLOWED may only shrink, and every entry needs a justification.
const root = fileURLToPath(new URL('../', import.meta.url));
const read = (path) => readFileSync(`${root}${path}`, 'utf8');

const SURFACES = [
  'src/components/StackPopupSurface.css',
  'src/components/StackGitPanel.css',
  'src/components/ThemeEditor.svelte',
  'src/components/StackConfirmDialog.svelte',
];

// path -> [{ literal, why }]. Empty by default: add only literals an <input type=color>/fallback truly needs.
const ALLOWED = {};

const COLOR_LITERAL = /#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{4}|[0-9a-fA-F]{3})(?![0-9a-zA-Z_-])|\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch)\(/gi;

// Markup + <style> only; <script> and comments are not rendered color declarations.
function renderedText(path) {
  let source = read(path);
  if (path.endsWith('.svelte')) source = source.replace(/<script[\s\S]*?<\/script>/g, '');
  return source.replace(/\/\*[\s\S]*?\*\//g, '').replace(/<!--[\s\S]*?-->/g, '');
}

export function colorLiterals(path) {
  const allowed = (ALLOWED[path] ?? []).map((entry) => entry.literal.toLowerCase());
  return [...renderedText(path).matchAll(COLOR_LITERAL)].map((match) => match[0]).filter((literal) => !allowed.includes(literal.toLowerCase()));
}

for (const path of SURFACES) {
  test(`VIS-27: ${path} has zero raw color literals (use --js-* tokens)`, () => {
    assert.deepEqual(colorLiterals(path), []);
  });
}

test('VIS-27: every allowlist entry is justified and names a guarded surface', () => {
  const problems = [];
  for (const [path, entries] of Object.entries(ALLOWED)) {
    if (!SURFACES.includes(path)) problems.push(`${path} is not a guarded surface`);
    for (const entry of entries) if (!(entry.why && entry.why.length > 15)) problems.push(`${path} ${entry.literal} needs a justification`);
  }
  assert.deepEqual(problems, []);
});

// Checks collect violations (structured, with messages) and a single deepEqual reports them all.
const expectMatch = (problems, text, re, message) => { if (!re.test(text)) problems.push(message); };
const expectNoMatch = (problems, text, re, message) => { if (re.test(text)) problems.push(message); };
const NON_GLOBAL_COLOR = new RegExp(COLOR_LITERAL.source, 'i');

const GIT_TOKENS = ['added', 'modified', 'deleted', 'renamed', 'untracked', 'conflict'];

test('VIS-27: tokens.css defines --js-git-* semantic tokens from theme palette variables, not raw colors', () => {
  const declarations = new Map();
  postcss.parse(read('src/ui/tokens.css')).walkDecls(/^--js-git-/, (decl) => declarations.set(decl.prop, decl.value));
  const problems = [];
  for (const name of GIT_TOKENS) {
    const value = declarations.get(`--js-git-${name}`);
    if (!value) { problems.push(`--js-git-${name} is not defined in src/ui/tokens.css`); continue; }
    expectMatch(problems, value, /var\(--js-color-[a-z-]+/, `--js-git-${name} must derive from var(--js-color-*): ${value}`);
    expectNoMatch(problems, value, NON_GLOBAL_COLOR, `--js-git-${name} must not contain a raw color: ${value}`);
  }
  assert.deepEqual(problems, []);
});

test('VIS-27: StackGitPanel git status classes consume the --js-git-* tokens', () => {
  const rules = [];
  postcss.parse(read('src/components/StackGitPanel.css')).walkRules((rule) => rules.push(rule));
  const problems = [];
  for (const name of GIT_TOKENS) {
    const consumes = rules.some((rule) => rule.selectors.some((selector) => selector.includes(`.git-status-${name}`))
      && rule.nodes.some((node) => node.type === 'decl' && node.value.includes(`var(--js-git-${name}`)));
    if (!consumes) problems.push(`.git-status-${name} must use var(--js-git-${name})`);
  }
  assert.deepEqual(problems, []);
});

test('VIS-44: SpeechIndicatorSurface has no hard-coded #162d49; navy comes from a token', () => {
  const source = renderedText('src/components/SpeechIndicatorSurface.svelte');
  const problems = [];
  expectNoMatch(problems, source, /#162d49/i, 'hard-coded #162d49 remains');
  const used = [...source.matchAll(/var\((--js-[a-z0-9-]*(?:navy|alloy|orb|speech)[a-z0-9-]*)/g)].map((match) => match[1]);
  if (used.length === 0) problems.push('expected a --js-*navy/alloy/orb/speech token reference in the orb styles');
  const definitions = read('src/ui/tokens.css') + read('src/app.css');
  for (const token of new Set(used)) expectMatch(problems, definitions, new RegExp(`${token}\s*:`), `${token} must be defined in src/ui/tokens.css or src/app.css`);
  assert.deepEqual(problems, []);
});

function mediaBlocks(css) {
  const blocks = [];
  postcss.parse(css).walkAtRules('media', (rule) => blocks.push(rule));
  return blocks;
}

test('VIS-11: app.css splits forced-colors and prefers-contrast into separate media blocks', () => {
  const blocks = mediaBlocks(read('src/app.css'));
  const merged = blocks.filter((rule) => /forced-colors/.test(rule.params) && /prefers-contrast/.test(rule.params));
  assert.deepEqual(merged.map((rule) => rule.params), [], 'forced-colors and prefers-contrast must not share one @media rule list');
  const hasMore = blocks.some((rule) => /prefers-contrast:\s*more/.test(rule.params));
  const hasForced = blocks.some((rule) => /forced-colors:\s*active/.test(rule.params));
  assert.deepEqual({ hasMore, hasForced }, { hasMore: true, hasForced: true }, 'need both @media (prefers-contrast: more) and @media (forced-colors: active)');
});

test('VIS-11: forced-colors block maps selected/active/focused to Highlight/HighlightText and disabled to GrayText', () => {
  const forced = mediaBlocks(read('src/app.css')).filter((rule) => /forced-colors:\s*active/.test(rule.params)).map((rule) => rule.toString()).join('\n');
  const problems = [];
  expectMatch(problems, forced, /HighlightText/, 'selected text must use HighlightText');
  expectMatch(problems, forced, /GrayText/, 'disabled must use GrayText');
  expectMatch(problems, forced, /aria-selected|aria-current|aria-pressed|\.selected|\.active/, 'selected/active state selectors are required');
  expectMatch(problems, forced, /:focus-visible/, 'forced-colors block needs :focus-visible');
  expectMatch(problems, forced, /:disabled|aria-disabled/, 'forced-colors block needs a disabled selector');
  assert.deepEqual(problems, []);
});

const STATE_SELECTOR = /aria-selected|aria-pressed|aria-current|\.selected|\.active/;
const norm = (selector) => selector.replace(/["']/g, '').replace(/\s+/g, '');

test('VIS-11: prefers-contrast: more state cue is an outline or inset ring, never the border shorthand (no layout shift)', () => {
  const cues = [];
  const borders = [];
  for (const media of mediaBlocks(read('src/app.css')).filter((rule) => /prefers-contrast:\s*more/.test(rule.params) && !/forced-colors/.test(rule.params))) {
    media.walkRules((rule) => {
      if (!STATE_SELECTOR.test(rule.selector)) return;
      rule.walkDecls((decl) => {
        if (/^border(?:-(?:top|right|bottom|left))?$/.test(decl.prop) || /^border-(?:width|style)$/.test(decl.prop)) borders.push(`${rule.selector} { ${decl.prop}: ${decl.value} }`);
        if (decl.prop === 'outline' || decl.prop === 'outline-style' || (decl.prop === 'box-shadow' && /inset/.test(decl.value))) cues.push(`${decl.prop}: ${decl.value}`);
      });
    });
  }
  assert.deepEqual(borders, [], 'state selectors must not set border (shifts layout, loses to scoped selectors); use outline or an inset box-shadow');
  assert.ok(cues.length > 0, 'state selectors need an outline or inset box-shadow cue under prefers-contrast: more');
});

test('VIS-11: forced-colors Highlight treatment is scoped to leaf controls, not .selected/.active containers', () => {
  const treated = [];
  for (const media of mediaBlocks(read('src/app.css')).filter((rule) => /forced-colors:\s*active/.test(rule.params))) {
    media.walkRules((rule) => {
      let paints = false;
      rule.walkDecls((decl) => { if ((decl.prop === 'forced-color-adjust' && decl.value === 'none') || (/^background/.test(decl.prop) && /Highlight\b/.test(decl.value))) paints = true; });
      if (paints && STATE_SELECTOR.test(rule.selector)) treated.push(...rule.selectors.map(norm));
    });
  }
  const bare = treated.filter((selector) => /(?:^|,)\.(?:selected|active)$/.test(selector) || !/button|\[role=(?:row|tab|option)|\[role=/.test(selector));
  assert.deepEqual(bare, [], 'container classes like .selected/.active must not receive forced-color-adjust:none or a Highlight background');
  const joined = treated.join(' ');
  const missing = ['button[aria-pressed=true]', '[role=row][aria-selected=true]', '[role=tab][aria-selected=true]', '[role=option][aria-selected=true]', 'button[aria-current']
    .filter((leaf) => !joined.includes(leaf));
  assert.deepEqual(missing, [], `leaf controls must receive the Highlight treatment (found: ${[...new Set(treated)].join(' | ')})`);
});

test('VIS-11: prefers-contrast: more block strengthens contrast with theme tokens and avoids system colors', () => {
  const contrast = mediaBlocks(read('src/app.css')).filter((rule) => /prefers-contrast:\s*more/.test(rule.params) && !/forced-colors/.test(rule.params)).map((rule) => rule.toString()).join('\n');
  const problems = [];
  if (contrast.length === 0) problems.push('missing prefers-contrast: more only block');
  expectNoMatch(problems, contrast, /\b(?:Highlight|HighlightText|CanvasText|GrayText|ButtonText)\b/, 'prefers-contrast:more must use theme tokens, not system colors');
  expectMatch(problems, contrast, /var\(--js-color-/, 'prefers-contrast:more must use var(--js-color-*) tokens');
  assert.deepEqual(problems, []);
});
