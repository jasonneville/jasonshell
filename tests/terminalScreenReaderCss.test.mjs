import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

// VIS-14b: with screenReaderMode on, xterm renders `.xterm-accessibility` (tree + `.live-region`). The terminal
// stylesheet must not remove them from the accessibility tree: no `display: none` and no `visibility: hidden`
// on those selectors (visually-hidden clip/opacity techniques are fine). The helper textarea stays 1px.
const css = readFileSync(new URL('../src/components/TerminalPanelSurface.css', import.meta.url), 'utf8');

function declarationsFor(selector) {
  const blocks = [];
  for (const match of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const selectors = match[1].split(',').map((part) => part.trim());
    if (selectors.some((part) => part.includes(selector))) blocks.push(match[2]);
  }
  return blocks.join('\n');
}

for (const selector of ['.xterm-accessibility', '.xterm-accessibility-tree', '.live-region']) {
  test(`terminal CSS does not remove ${selector} from the accessibility tree`, () => {
    const declarations = declarationsFor(selector);
    assert.doesNotMatch(declarations, /display:\s*none/i);
    assert.doesNotMatch(declarations, /visibility:\s*hidden/i);
  });
}

test('terminal helper textarea stays visually hidden but focusable (not display:none)', () => {
  const declarations = declarationsFor('.xterm-helper-textarea');
  assert.match(declarations, /opacity:\s*0/);
  assert.doesNotMatch(declarations, /display:\s*none/i);
});
