import assert from 'node:assert/strict';
import test from 'node:test';
import postcss from 'postcss';
import { BUILTIN_THEME_PALETTES } from '../dist-tests/lib/builtinThemePalettes.generated.js';
import { SHELL_THEMES } from '../dist-tests/lib/themes.js';
import { COMPONENT_SLOT_PREFIX, COMPONENT_THEME_GROUPS, COMPONENT_THEME_SLOTS, COMPONENT_THEME_SLOT_TOKENS } from './support/componentThemeSlots.mjs';
import { memoryStorage } from './support/fakeRustUiState.mjs';
import { readRepoFileLf } from './support/repoSource.mjs';

// Component theme slots: every slot is an editable palette token that defaults to the generic token it replaces,
// so default looks stay identical while the editor can recolor one component without touching its role.
const appCss = readRepoFileLf('src/app.css');
const firstRoot = appCss.match(/^:root\s*\{([\s\S]*?)^\}/m)?.[1] ?? '';
const customRoot = appCss.match(/:root\[data-custom-theme\]\s*\{([\s\S]*?)\n\}/)?.[1] ?? '';
const statusLightDark = (token) => {
  const match = appCss.match(new RegExp(`${token}\\s*:\\s*light-dark\\(\\s*(#[0-9a-fA-F]{6})\\s*,\\s*(#[0-9a-fA-F]{6})\\s*\\)`));
  assert.ok(match, `${token} must remain a light-dark(light, dark) hex pair in app.css`);
  return { light: match[1].toLowerCase(), dark: match[2].toLowerCase() };
};

test('the slot catalog has unique tokens inside the allowed prefix families', () => {
  assert.equal(new Set(COMPONENT_THEME_SLOT_TOKENS).size, COMPONENT_THEME_SLOT_TOKENS.length);
  for (const token of COMPONENT_THEME_SLOT_TOKENS) assert.match(token, COMPONENT_SLOT_PREFIX);
});

test('every component slot is an editable palette token and no stray component-prefixed token exists', async () => {
  const { THEME_PALETTE_TOKENS } = await import('../dist-tests/lib/themePalette.js');
  const missing = COMPONENT_THEME_SLOT_TOKENS.filter((token) => !THEME_PALETTE_TOKENS.includes(token));
  assert.deepEqual(missing, [], 'slots missing from THEME_PALETTE_TOKENS (generator regex + app.css :root declaration)');
  const stray = THEME_PALETTE_TOKENS.filter((token) => COMPONENT_SLOT_PREFIX.test(token) && !COMPONENT_THEME_SLOT_TOKENS.includes(token));
  assert.deepEqual(stray, [], 'palette slot tokens not in tests/support/componentThemeSlots.mjs');
});

const declaredIn = (body, token) => [...body.matchAll(new RegExp('(?:^|[\\s;])' + token + '\\s*:\\s*([^;]+);', 'g'))].map((m) => m[1].trim());

test('app.css :root declares each slot exactly once as a bare alias of its generic token', () => {
  const actual = Object.fromEntries(COMPONENT_THEME_SLOTS.map(({ token }) => [token, declaredIn(firstRoot, token)]));
  const expected = Object.fromEntries(COMPONENT_THEME_SLOTS.map(({ token, generic }) => [token, ['var(' + generic + ')']]));
  assert.deepEqual(actual, expected);
});

test(':root[data-custom-theme] maps every slot to its --js-custom-* input exactly once', () => {
  const actual = Object.fromEntries(COMPONENT_THEME_SLOTS.map(({ token }) => [token, declaredIn(customRoot, token)]));
  const expected = Object.fromEntries(COMPONENT_THEME_SLOTS.map(({ token }) => [token, ['var(' + token.replace('--js-', '--js-custom-') + ')']]));
  assert.deepEqual(actual, expected);
});

for (const theme of SHELL_THEMES) {
  test(`${theme.id}: every slot preset equals its generic alias (status slots: mode-resolved hex)`, () => {
    const palette = BUILTIN_THEME_PALETTES[theme.id];
    for (const { token, generic, status } of COMPONENT_THEME_SLOTS) {
      if (status) {
        const hex = statusLightDark(generic)[theme.mode];
        assert.equal(String(palette[token]).toLowerCase(), hex, `${theme.id} ${token} must be the ${theme.mode}-mode ${generic} hex`);
      } else {
        assert.equal(palette[token], `var(${generic})`, `${theme.id} ${token}`);
      }
    }
  });
}

// ---- backfill: saved themes written before slots existed -------------------------------------------------------
const withoutSlots = (palette) => Object.fromEntries(Object.entries(palette).filter(([name]) => !COMPONENT_THEME_SLOT_TOKENS.includes(name)));
function legacyTheme(baseId, overrides = {}) {
  const preset = BUILTIN_THEME_PALETTES[baseId];
  for (const token of COMPONENT_THEME_SLOT_TOKENS) assert.equal(typeof preset[token], 'string', baseId + ' preset must define ' + token + ' (otherwise backfill checks are vacuous)');
  const base = withoutSlots(preset);
  const theme = SHELL_THEMES.find((item) => item.id === baseId);
  return { id: 'custom:legacy', label: 'Legacy', baseBuiltinId: baseId, mode: theme.mode, revision: 3,
    startingPalette: { ...base }, palette: { ...base, '--js-color-accent': '#123456' }, ...overrides };
}

test('legacy custom theme without slot keys validates and is backfilled from its base preset in palette and startingPalette', async () => {
  const { validateCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  for (const baseId of ['nord', 'base-light']) {
    const result = validateCustomTheme(legacyTheme(baseId));
    for (const token of COMPONENT_THEME_SLOT_TOKENS) {
      assert.equal(result.palette[token], BUILTIN_THEME_PALETTES[baseId][token], `${baseId} palette ${token}`);
      assert.equal(result.startingPalette[token], BUILTIN_THEME_PALETTES[baseId][token], `${baseId} startingPalette ${token}`);
    }
    assert.equal(result.palette['--js-color-accent'], '#123456', 'core edits are untouched by backfill');
    assert.equal(result.revision, 3);
  }
});

test('backfill fills only the missing slot keys and keeps explicit slot overrides', async () => {
  const { validateCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  const preset = BUILTIN_THEME_PALETTES.nord;
  const partial = Object.fromEntries(COMPONENT_THEME_SLOT_TOKENS.slice(0, 5).map((token) => [token, preset[token]]));
  const theme = legacyTheme('nord');
  theme.palette = { ...theme.palette, ...partial, '--js-taskbar-item-active-tint': '#abcdef' };
  const result = validateCustomTheme(theme);
  assert.equal(result.palette['--js-taskbar-item-active-tint'], '#abcdef');
  assert.equal(result.palette['--js-terminal-cursor'], preset['--js-terminal-cursor']);
  assert.equal(result.startingPalette['--js-taskbar-item-active-tint'], preset['--js-taskbar-item-active-tint']);
});

test('backfill never invents core tokens: a theme missing a core token is still rejected', async () => {
  const { validateCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  for (const where of ['palette', 'startingPalette']) {
    const theme = legacyTheme('nord');
    delete theme[where]['--js-color-accent'];
    assert.throws(() => validateCustomTheme(theme), undefined, `${where} missing --js-color-accent`);
  }
});

test('backfill does not make unknown or invalid slot-prefixed keys acceptable', async () => {
  const { validateCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  const unknown = legacyTheme('nord');
  unknown.palette['--js-taskbar-not-a-slot'] = '#ffffff';
  assert.throws(() => validateCustomTheme(unknown));
  const invalid = legacyTheme('nord');
  invalid.palette['--js-taskbar-item-active-tint'] = 'url(https://evil.example/)';
  assert.throws(() => validateCustomTheme(invalid));
});

test('saved state load backfills legacy themes (first-paint cache path) and a saved copy round-trips with all slots', async () => {
  const { loadSavedThemeState } = await import('../dist-tests/lib/themePersistence.js');
  const envelope = { version: 1, revision: 'fixture:1', selectedId: 'custom:legacy', customThemes: [legacyTheme('dracula')] };
  const storage = memoryStorage([['jasonshell.themes.v1', JSON.stringify(envelope)]]);
  const loaded = loadSavedThemeState(storage);
  assert.equal(loaded.error, null);
  assert.equal(loaded.readOnly, false);
  assert.equal(loaded.state.selectedId, 'custom:legacy');
  const [theme] = loaded.state.customThemes;
  for (const token of COMPONENT_THEME_SLOT_TOKENS) assert.equal(theme.palette[token], BUILTIN_THEME_PALETTES.dracula[token], token);
});

test('createCustomTheme copies from a preset carry every slot alias into palette and startingPalette', async () => {
  const { createCustomTheme } = await import('../dist-tests/lib/themePalette.js');
  const theme = createCustomTheme('nord', 'Copy', 'custom:copy');
  for (const token of COMPONENT_THEME_SLOT_TOKENS) {
    assert.equal(typeof theme.palette[token], 'string', token);
    assert.equal(theme.palette[token], BUILTIN_THEME_PALETTES.nord[token], token);
    assert.equal(theme.startingPalette[token], BUILTIN_THEME_PALETTES.nord[token], token);
  }
});

test('setting a slot leaves its generic role token untouched, and resolves through the alias until overridden', async () => {
  const { createCustomTheme, setThemePaletteColor, resolveThemePaletteColor } = await import('../dist-tests/lib/themePalette.js');
  const theme = createCustomTheme('nord', 'Copy', 'custom:copy');
  const edited = setThemePaletteColor(theme.palette, '--js-taskbar-item-active-tint', '#123456');
  assert.equal(edited['--js-taskbar-item-active-tint'], '#123456');
  assert.equal(edited['--js-color-accent'], theme.palette['--js-color-accent']);
  assert.equal(resolveThemePaletteColor(theme.palette, '--js-taskbar-item-active-tint'), resolveThemePaletteColor(theme.palette, '--js-color-accent'));
});

// ---- CSS wiring: consumers read the slot, not the generic role ---------------------------------------------------
// Structured: parse with postcss and compare the var() references each consumer declaration reads.
const refs = (value) => [...value.matchAll(/var\((--js-[\w-]+)/g)].map((m) => m[1]);
function declarations(path) {
  const root = postcss.parse(readRepoFileLf(path), { from: path });
  const found = [];
  root.walkDecls((d) => found.push({ selector: d.parent?.selector?.replace(/\s+/g, ' ') ?? '', prop: d.prop, value: d.value }));
  return found;
}
const readers = (path) => { const list = declarations(path); return (token) => list.filter((d) => refs(d.value).includes(token)); };
const mixRefs = (list, base) => list.filter((d) => d.value.startsWith('color-mix(') || d.value.includes('color-mix(')).filter((d) => base.some((b) => refs(d.value).includes(b)));

test('BottomBar.css: active tile mixes read --js-taskbar-item-active-tint and not the accent role', () => {
  const list = declarations('src/components/BottomBar.css');
  const tileMixes = mixRefs(list, ['--js-bg-bar', '--js-taskbar-bg']).filter((d) => d.selector.includes('task-button') && d.selector.includes('active'));
  assert.ok(tileMixes.length >= 2, 'active tile base + gradient mixes exist');
  assert.deepEqual(tileMixes.map((d) => [...new Set(refs(d.value).filter((r) => !/bg-bar|taskbar-bg/.test(r)))]), tileMixes.map(() => ['--js-taskbar-item-active-tint']));
  assert.deepEqual(mixRefs(list, ['--js-color-accent']), [], 'no accent-tinted color-mix remains on the taskbar');
});

test('BottomBar.css: attention band reads --js-taskbar-attention and nothing reads --js-status-warning directly', () => {
  const list = declarations('src/components/BottomBar.css');
  const band = list.find((d) => d.prop === '--task-attention-band');
  assert.deepEqual(refs(band?.value ?? ''), ['--js-taskbar-attention']);
  assert.deepEqual(readers('src/components/BottomBar.css')('--js-status-warning'), []);
});

test('BottomBar.css: toast cue reads --js-taskbar-toast, not the generic warning border', () => {
  const list = declarations('src/components/BottomBar.css');
  const toast = list.filter((d) => d.prop === 'box-shadow' && /task-group-toasted|task-window-attention/.test(d.selector) && d.value.startsWith('inset 0 2px 0'));
  assert.ok(toast.length >= 2, 'toast cue declarations exist');
  assert.deepEqual(toast.map((d) => refs(d.value)), toast.map(() => ['--js-taskbar-toast']));
  assert.deepEqual(readers('src/components/BottomBar.css')('--js-color-warning-border'), []);
});

test('BottomBar.css: busy/activity cue, bar fill and active group read their slots', () => {
  const list = declarations('src/components/BottomBar.css');
  const pick = (selector, prop) => refs(list.find((d) => d.selector === selector && d.prop === prop)?.value ?? '');
  assert.deepEqual(refs(list.find((d) => d.prop === '--task-activity-cue')?.value ?? ''), ['--js-taskbar-activity']);
  assert.deepEqual(pick('.bottom-bar.surface', 'background'), ['--js-taskbar-bg']);
  assert.deepEqual(pick('.bottom-bar .task-group-active', 'background'), ['--js-taskbar-group-active-bg']);
  assert.deepEqual(pick('.bottom-bar .task-group-active', 'border-color'), ['--js-taskbar-group-active-border']);
});

test('TerminalPanelSurface.css: active tab mixes read --js-terminal-tab-active-tint; focused pane border reads its slot', () => {
  const list = declarations('src/components/TerminalPanelSurface.css');
  const tabMixes = mixRefs(list, ['--js-bg-bar', '--js-terminal-header-bg']);
  assert.ok(tabMixes.length >= 2, 'active tab base + hover mixes exist');
  assert.deepEqual(tabMixes.map((d) => refs(d.value).includes('--js-terminal-tab-active-tint')), tabMixes.map(() => true));
  assert.deepEqual(mixRefs(list, ['--js-color-accent']), []);
  assert.deepEqual(readers('src/components/TerminalPanelSurface.css')('--js-terminal-pane-focus-border').map((d) => d.prop), ['border-color']);
});

test('TopBar.css: notification badge background reads --js-notification-badge-bg; bar fill and border read top bar slots', () => {
  const list = declarations('src/components/TopBar.css');
  const badge = list.find((d) => d.selector === '.top-bar .top-bar-notification-badge' && d.prop === 'background');
  assert.deepEqual(refs(badge?.value ?? ''), ['--js-notification-badge-bg']);
  const read = readers('src/components/TopBar.css');
  assert.deepEqual([read('--js-topbar-bg').length > 0, read('--js-topbar-border').length > 0], [true, true]);
});

// ---- the editor catalog (src) and this suite's catalog must not drift --------------------------------------------
test('src/lib/componentThemeSlots.ts catalog equals the test catalog (tokens, order, groups, labels, generic, status)', async () => {
  const src = await import('../dist-tests/lib/componentThemeSlots.js');
  const shape = (list) => list.map(({ token, generic, group, label, status }) => ({ token, generic, group, label, status: Boolean(status) }));
  assert.deepEqual(shape(src.COMPONENT_THEME_SLOTS), shape(COMPONENT_THEME_SLOTS));
  assert.deepEqual([...src.COMPONENT_THEME_GROUPS], [...COMPONENT_THEME_GROUPS]);
  const perGroup = Object.groupBy(src.COMPONENT_THEME_SLOTS, (entry) => entry.group);
  for (const [group, entries] of Object.entries(perGroup)) {
    assert.equal(new Set(entries.map((entry) => entry.label)).size, entries.length, `${group} labels are unique`);
  }
});

// ---- forced colors: the notification badge keeps system colors whatever slot color is chosen ---------------------
test('TopBar.css: the notification badge has a forced-colors rule using Highlight / HighlightText', () => {
  const path = 'src/components/TopBar.css';
  const root = postcss.parse(readRepoFileLf(path), { from: path });
  const found = [];
  root.walkAtRules('media', (media) => {
    if (!/forced-colors:\s*active/.test(media.params)) return;
    media.walkRules((rule) => {
      if (rule.selectors.includes('.top-bar .top-bar-notification-badge')) rule.walkDecls((d) => found.push([d.prop, d.value]));
    });
  });
  const value = (prop) => found.filter(([name]) => name === prop).map(([, v]) => v).at(-1);
  assert.deepEqual([value('background'), value('color')], ['Highlight', 'HighlightText']);
});
