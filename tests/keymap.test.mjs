import assert from 'node:assert/strict';
import { test } from 'node:test';

import { buildKeymap, isReservedChord, parseBinding } from '../dist-tests/features/settings/keymap.js';

// Contract section 6.3. Names/shapes (chosen by the test owner):
//   parseBinding(binding: string) -> { ctrl, alt, shift, key } | null   (key is the canonical key code: 'K', 'Space', 'Backquote', '1')
//   isReservedChord(binding: string) -> boolean
//   buildKeymap({ global, custom, terminal }) -> Map<keyCode, { key, bindings: { scope, id, label, binding }[], reserved, conflict }>
//     each scope is an array of { id, label, binding }; scope values are 'global' | 'custom' | 'terminal'.
//     The map has an entry for every key that is bound or is the key of a reserved chord.

test('parseBinding reads modifiers and key codes', () => {
  assert.deepEqual(parseBinding('Ctrl+Alt+K'), { ctrl: true, alt: true, shift: false, key: 'K' });
  assert.deepEqual(parseBinding('Alt+Backquote'), { ctrl: false, alt: true, shift: false, key: 'Backquote' });
  assert.deepEqual(parseBinding('Ctrl+Space'), { ctrl: true, alt: false, shift: false, key: 'Space' });
  assert.deepEqual(parseBinding('Alt+1'), { ctrl: false, alt: true, shift: false, key: '1' });
  assert.deepEqual(parseBinding('Ctrl+Shift+C'), { ctrl: true, alt: false, shift: true, key: 'C' });
});

test('parseBinding rejects non-canonical input', () => {
  for (const bad of ['', 'K', 'Ctrl+', 'Ctrl+Alt', 'Foo+K', 'ctrl+k', 'Alt+k', 'Alt+Q\n', 'Ctrl+Ctrl+K', 'Alt+Unknown', null, undefined, 5]) {
    assert.equal(parseBinding(bad), null, String(bad));
  }
});

test('isReservedChord flags refused chords only', () => {
  for (const chord of ['Ctrl+A', 'Ctrl+C', 'Ctrl+V', 'Ctrl+X', 'Ctrl+Y', 'Ctrl+Z', 'Alt+Space', 'Ctrl+F', 'Ctrl+Shift+C']) {
    assert.equal(isReservedChord(chord), true, chord);
  }
  for (const chord of ['Ctrl+Space', 'Alt+K', 'Alt+Backquote', 'Ctrl+D', 'Alt+C', 'Ctrl+Shift+V', 'nonsense', '']) {
    assert.equal(isReservedChord(chord), false, chord);
  }
});

const global = [
  { id: 'search', label: 'Search', binding: 'Ctrl+Space' },
  { id: 'terminal', label: 'Terminal', binding: 'Alt+Backquote' },
  { id: 'stackBrowser', label: 'Stack Browser', binding: 'Alt+1' }
];

test('buildKeymap keys by key code with scope-tagged bindings', () => {
  const map = buildKeymap({ global, custom: [{ id: 'c1', label: 'Custom 1', binding: 'Alt+K' }], terminal: [{ id: 'copy', label: 'Copy', binding: 'Ctrl+Shift+C' }] });
  assert.ok(map instanceof Map);
  assert.deepEqual(map.get('Space').bindings, [{ scope: 'global', id: 'search', label: 'Search', binding: 'Ctrl+Space' }]);
  assert.equal(map.get('Space').key, 'Space');
  assert.equal(map.get('Backquote').bindings[0].binding, 'Alt+Backquote');
  assert.equal(map.get('1').bindings[0].id, 'stackBrowser');
  assert.deepEqual(map.get('K').bindings.map((b) => b.scope), ['custom']);
  assert.deepEqual(map.get('K').reserved, false);
  assert.equal(map.get('K').conflict, false);
});

test('reserved chords mark their key reserved, even when unbound', () => {
  const map = buildKeymap({ global: [], custom: [], terminal: [{ id: 'copy', label: 'Copy', binding: 'Ctrl+Shift+C' }] });
  assert.equal(map.get('C').reserved, true);
  assert.equal(map.get('C').bindings.length, 1);
  for (const key of ['A', 'V', 'X', 'Y', 'Z', 'F', 'Space']) assert.equal(map.get(key)?.reserved, true, key);
});

test('the same chord bound in two scopes is a conflict; different chords on one key are not', () => {
  const clash = buildKeymap({
    global: [{ id: 'settings', label: 'Settings', binding: 'Alt+O' }],
    custom: [{ id: 'c1', label: 'Custom 1', binding: 'Alt+O' }],
    terminal: []
  });
  assert.equal(clash.get('O').conflict, true);
  assert.equal(clash.get('O').bindings.length, 2);

  const distinct = buildKeymap({
    global: [{ id: 'settings', label: 'Settings', binding: 'Alt+O' }],
    custom: [{ id: 'c1', label: 'Custom 1', binding: 'Ctrl+Alt+O' }],
    terminal: []
  });
  assert.equal(distinct.get('O').conflict, false);
  assert.equal(distinct.get('O').bindings.length, 2);
});

test('invalid bindings are ignored instead of throwing', () => {
  const map = buildKeymap({ global: [{ id: 'x', label: 'X', binding: 'nope' }], custom: [], terminal: [] });
  assert.equal([...map.values()].some((state) => state.bindings.length > 0), false);
});
