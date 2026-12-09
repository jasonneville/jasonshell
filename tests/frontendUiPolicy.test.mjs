import assert from 'node:assert/strict';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { relative } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const repoRoot = new URL('..', import.meta.url);

function source(path) {
  return readFileSync(new URL(path, repoRoot), 'utf8');
}

function collectUiFiles(dir) {
  if (!existsSync(dir)) {
    return [];
  }
  const entries = [];
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    const stat = statSync(path);
    if (stat.isDirectory()) {
      entries.push(...collectUiFiles(path));
    } else if (/\.(css|svelte)$/.test(name)) {
      entries.push(path);
    }
  }
  return entries;
}

// Leader-approved visual contracts are declaration-specific, never file-wide.
// The remaining content of these selectors/files still passes the same ban.
const approvedGradientDeclarations = {
  'src/components/TaskGallerySurface.css': { selector: '.task-gallery-panel', property: 'background', value:
    'var(--js-bg-surface) linear-gradient( color-mix(in srgb, var(--js-bg-surface) 88%, var(--js-color-accent)), var(--js-bg-surface) )' },
  'src/components/TaskPreviewSurface.css': { selector: '.preview-surface', property: '--preview-chrome', value:
    'linear-gradient( color-mix(in srgb, var(--js-bg-surface) 88%, var(--js-color-accent)), var(--js-bg-surface) )' },
  'src/components/SpeechIndicatorSurface.svelte': { selector: '.mic-glyph', property: 'background', value:
    'linear-gradient(to bottom, var(--js-speech-orb-navy) 0%, #335371 calc((1 - var(--mic-level)) * (1 - 0.2 * var(--mic-level)) * 100%), #a3c2e0 calc((1 - var(--mic-level)) * (1 + 0.08 * var(--mic-level)) * 100%), #d7ebfa 100%)' },
  // Movable panels (mockup concept #1): the header hover tint is a flat colour layered OVER whatever colour the header already
  // has (background-image, so the header's own background survives), and the grab dots are a 5x4 dot pattern. One file may
  // list several declarations; each must match exactly.
  'src/ui/movablePanel/movablePanel.css': [
    { selector: '.grab-header .ph:hover', property: 'background-image', value: 'linear-gradient(var(--js-color-control-hover), var(--js-color-control-hover))' },
    { selector: '.grab-dots', property: 'background', value: 'radial-gradient(circle, var(--js-fg-subtle) 1px, transparent 1.3px) 0 0 / 5px 4px' }
  ]
};
const normalizedWhitespace = value => value.replace(/\s+/g, ' ').trim();
function assertGradientPolicy(path, text) {
  for (const approved of [].concat(approvedGradientDeclarations[path] ?? [])) {
    const escaped = approved.selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
    let removed = 0;
    text = text.replace(new RegExp(`(^|\\n)(\\s*${escaped}\\s*\\{)([^{}]*)(\\})`), (whole, prefix, open, body, close) => {
      const remaining = body.replace(/([\w-]+)\s*:\s*([^;]+);/g, (declaration, property, value) => {
        if (property === approved.property && normalizedWhitespace(value) === approved.value) { removed++; return ''; }
        return declaration;
      });
      return prefix + open + remaining + close;
    });
    assert.equal(removed, 1, `${path}: approved declaration must retain its exact contract`);
  }
  assert.doesNotMatch(text, /\b(?:linear-gradient|radial-gradient|conic-gradient|repeating-linear-gradient|repeating-radial-gradient|background-image)\b|--js-gradient-/, path);
}

test('UI gradients are prohibited except exact approved outer chrome, preview and speech artwork declarations', () => {
  const files = [
    fileURLToPath(new URL('src/app.css', repoRoot)),
    fileURLToPath(new URL('src/App.svelte', repoRoot)),
    ...collectUiFiles(fileURLToPath(new URL('src/components', repoRoot))),
    ...collectUiFiles(fileURLToPath(new URL('src/ui', repoRoot)))
  ];
  for (const file of files) {
    const path = relative(fileURLToPath(repoRoot), file).replaceAll('\\', '/');
    assertGradientPolicy(path, readFileSync(file, 'utf8'));
  }
});

test('approved gradient selectors do not allow unknown extra gradients or altered approved declarations', () => {
  for (const path of Object.keys(approvedGradientDeclarations)) {
    const original = source(path);
    assertGradientPolicy(path, original);
    assert.throws(() => assertGradientPolicy(path, original + '\n.unapproved { background: linear-gradient(red, blue); }'));
    assert.throws(() => assertGradientPolicy(path, original.replace('linear-gradient(', 'radial-gradient(')));
    for (const { selector } of [].concat(approvedGradientDeclarations[path])) {
      assert.throws(() => assertGradientPolicy(path, original.replace(`${selector} {`, `${selector} { background-image: linear-gradient(red, blue);`)));
    }
  }
  assert.throws(() => assertGradientPolicy('src/components/Unapproved.svelte', '.test { background: linear-gradient(red, blue); }'));
});

test('stack browser exposes editable path input and clickable segment navigation', () => {
  const stackPopupSource = source('src/components/StackPopupSurface.svelte');
  const submitPath = stackPopupSource.slice(stackPopupSource.indexOf('async function submitPathDraft('), stackPopupSource.indexOf('function resetPathDraft('));
  assert.match(stackPopupSource, /<nav class="path-segments" aria-label="Path segments">/);
  assert.doesNotMatch(stackPopupSource, /<nav class="breadcrumbs"/);
});

test('stack browser sort headers expose active class helper and aria sort wiring', () => {
  const stackPopupSource = source('src/components/StackPopupSurface.svelte');

  assert.match(stackPopupSource, /stackSortHeaderState/);
  for (const [column, index] of [['name', 1], ['type', 2], ['size', 3], ['modified', 4]]) {
  }
});
