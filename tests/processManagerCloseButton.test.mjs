import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { control } from './support/svelteControls.mjs';
import { ruleDeclarations } from './support/designTokens.mjs';

const processManagerSource = readFileSync(new URL('../src/components/ProcessManagerSurface.svelte', import.meta.url), 'utf8');
const processManagerCss = readFileSync(new URL('../src/components/ProcessManagerSurface.css', import.meta.url), 'utf8');
const processManagerWrapper = readFileSync(new URL('../src/lib/processManager.ts', import.meta.url), 'utf8');

function functionBody(source, name) {
  const start = source.indexOf(`function ${name}`);
  assert.notEqual(start, -1, `${name} exists`);
  const braceStart = source.indexOf('{', start);
  let depth = 0;
  for (let index = braceStart; index < source.length; index += 1) {
    const char = source[index];
    if (char === '{') depth += 1;
    if (char === '}') depth -= 1;
    if (depth === 0) return source.slice(braceStart + 1, index);
  }
  assert.fail(`${name} body closes`);
}

function cssRule(source, selector) {
  const escapedSelector = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const match = source.match(new RegExp(`${escapedSelector}\\s*\\{([\\s\\S]*?)\\n\\}`));
  assert.ok(match, `${selector} rule exists`);
  return match[1];
}

test('process manager has an accessible token-styled close button with header and focus affordances', () => {
  const closeBody = functionBody(processManagerSource, 'requestClose');
  const closeButtonRule = cssRule(processManagerCss, '.process-manager-close-button');
  const headerRule = cssRule(processManagerCss, '.process-manager-header');

  const close = control('src/components/ProcessManagerSurface.svelte', 'Close process manager');
  assert.equal(close.name, 'IconButton');
  assert.equal(close.attrs.icon, 'close');
  assert.equal(close.attrs.class, 'process-manager-close-button');
  assert.equal(close.attrs.onclick, '() => void requestClose()');
  assert.match(closeBody, /closeSurface\(\)/);
  assert.match(closeBody, /await hideProcessManager\(\)/);
  assert.match(processManagerWrapper, /export function hideProcessManager\(\): Promise<void>/);

  assert.match(headerRule, /display:\s*grid/);
  assert.match(headerRule, /grid-template-columns:\s*auto minmax\(0,\s*1fr\) auto auto auto/);
  assert.match(headerRule, /grid-template-areas:\s*'dots title actions chip close'\s*'status status status status status'/);
  assert.equal(ruleDeclarations('src/components/ProcessManagerSurface.css', '.process-manager-header').padding, '6px 8px');
  assert.match(processManagerCss, /\.process-manager-title\s*\{[^}]*grid-area:\s*title/);
  assert.match(cssRule(processManagerCss, '.process-manager-actions'), /grid-area:\s*actions/);
  assert.match(processManagerCss, /\.process-manager-header \.process-manager-status\s*\{[^}]*grid-area:\s*status/);
  assert.match(closeButtonRule, /grid-area:\s*close/);
  assert.doesNotMatch(closeButtonRule, /position:\s*absolute|(?:^|;)\s*(?:top|right):/);
});
