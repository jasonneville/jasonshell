import assert from 'node:assert/strict';
import test from 'node:test';
import { THEME_PALETTE_TOKENS } from '../dist-tests/lib/themePalette.js';
import { getThemeTokenUsage } from '../dist-tests/lib/themeTokenUsage.js';

test('every editable palette token documents where it is used', () => {
  assert.ok(THEME_PALETTE_TOKENS.length > 0);
  for (const token of THEME_PALETTE_TOKENS) {
    const usage = getThemeTokenUsage(token);
    assert.equal(usage.token, token);
    assert.equal(typeof usage.summary, 'string', token);
    assert.ok(usage.summary.trim().length > 0, `${token} has a summary`);
    assert.ok(Array.isArray(usage.regions), `${token} regions is an array`);
    assert.ok(usage.regions.length > 0, `${token} is shown somewhere in the map`);
    assert.equal(new Set(usage.regions).size, usage.regions.length, `${token} regions are unique`);
    for (const region of usage.regions) assert.match(region, /^[a-z][a-z0-9-]*$/, `${token} region id shape`);
  }
});

test('core fields map to schematic regions and unknown tokens are rejected', () => {
  for (const token of ['--js-color-bg', '--js-color-surface', '--js-color-surface-raised', '--js-color-text', '--js-color-text-muted', '--js-color-accent', '--js-color-border']) {
    assert.ok(getThemeTokenUsage(token).regions.length > 0, `${token} is visible in the map`);
  }
  assert.throws(() => getThemeTokenUsage('--js-not-a-token'));
});

test('--js-bg-active summary no longer claims the active taskbar tile or terminal tab (those follow component slots)', () => {
  assert.doesNotMatch(getThemeTokenUsage('--js-bg-active').summary, /taskbar (?:item|tile)|terminal tab/i);
});

test('component slot tokens document themselves and spotlight a real map region', async () => {
  const { COMPONENT_THEME_SLOT_TOKENS } = await import('./support/componentThemeSlots.mjs');
  for (const token of COMPONENT_THEME_SLOT_TOKENS) {
    const usage = getThemeTokenUsage(token);
    assert.ok(usage.summary.trim().length > 0, token + ' summary');
    assert.ok(usage.regions.length > 0, token + ' regions');
  }
  assert.ok(getThemeTokenUsage('--js-taskbar-item-active-tint').regions.includes('taskbar-active'));
  assert.ok(getThemeTokenUsage('--js-taskbar-attention').regions.includes('taskbar-attention'));
  assert.ok(getThemeTokenUsage('--js-notification-badge-bg').regions.includes('notification-badge'));
});
