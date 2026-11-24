import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { control } from './support/svelteControls.mjs';
import { resolveDesignTokens } from './support/designTokens.mjs';

const commandPanelSource = readFileSync(new URL('../src/components/CommandPanelSurface.svelte', import.meta.url), 'utf8');
const commandPanelCss = readFileSync(new URL('../src/components/CommandPanelSurface.css', import.meta.url), 'utf8');

test('quick commands surface uses shared shell theme tokens for primary surfaces', () => {
  for (const token of [
    '--js-surface',
    '--js-color-surface-raised',
    '--js-color-surface-sunken',
    '--js-color-border-soft',
    '--js-color-text',
    '--js-color-text-muted',
    '--js-color-accent-border',
    '--js-elevation-2',
    '--js-color-success-border',
    '--js-color-surface-overlay',
    '--js-color-border',
    '--js-color-error',
    '--js-color-error-border'
  ]) {
    assert.match(commandPanelCss, new RegExp(`var\\(${token}(?:\\)|,)`), `missing ${token}`);
  }

  assert.doesNotMatch(commandPanelCss, /#[0-9a-f]{3,8}\b/i, 'raw hex in themed surface');
  assert.match(commandPanelCss, /\.delete-confirm-backdrop \{/);
  assert.match(commandPanelCss, /position: fixed;/);
  assert.match(commandPanelCss, /inset: 0;/);
  assert.match(resolveDesignTokens(commandPanelCss), /z-index: 80;/);
  assert.match(resolveDesignTokens(commandPanelCss), /\.delete-confirm-dialog \{[\s\S]*box-shadow: var\(--js-shadow-panel\);[\s\S]*width: min\(28rem, calc\(100vw - 1.5rem\)\);/);
  assert.match(commandPanelCss, /command-transcript-token--url/);
});
