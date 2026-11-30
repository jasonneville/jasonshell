import assert from 'node:assert/strict';
import test from 'node:test';

import {
  DEFAULT_TERMINAL_KEYBINDINGS,
  TERMINAL_KEYBINDING_DEFINITIONS,
  canonicalizeTerminalChord,
  chordFromKeyboardEvent,
  formatTerminalChord,
  normalizeTerminalKeybindings,
  terminalKeybindingForChord,
  terminalKeybindingOverrides,
  validateTerminalChord
} from '../dist-tests/features/terminal/terminalKeybindings.js';
import { handleTerminalKey } from '../dist-tests/features/terminal/terminalKeyHandler.js';

const ev = (init = {}) => ({ type: 'keydown', code: '', key: '', ctrlKey: false, altKey: false, shiftKey: false, metaKey: false, ...init });
const IDS = ['splitRight', 'splitDown', 'closePane', 'focusPaneLeft', 'focusPaneRight', 'focusPaneUp', 'focusPaneDown', 'previousCommand', 'nextCommand'];

test('definitions list the nine actions with their labels in order', () => {
  assert.deepEqual(TERMINAL_KEYBINDING_DEFINITIONS.map((d) => d.id), IDS);
  assert.deepEqual(TERMINAL_KEYBINDING_DEFINITIONS.map((d) => d.label), [
    'Split pane right', 'Split pane down', 'Close pane', 'Focus pane left', 'Focus pane right',
    'Focus pane up', 'Focus pane down', 'Previous command', 'Next command'
  ]);
});

test('defaults match the contract', () => {
  assert.deepEqual({ ...DEFAULT_TERMINAL_KEYBINDINGS }, {
    splitRight: 'Alt+Shift+=', splitDown: 'Alt+Shift+-', closePane: 'Ctrl+Shift+W',
    focusPaneLeft: 'Alt+ArrowLeft', focusPaneRight: 'Alt+ArrowRight', focusPaneUp: 'Alt+ArrowUp', focusPaneDown: 'Alt+ArrowDown',
    previousCommand: 'Ctrl+ArrowUp', nextCommand: 'Ctrl+ArrowDown'
  });
});

test('default chords are valid, canonical and unique', () => {
  for (const chord of Object.values(DEFAULT_TERMINAL_KEYBINDINGS)) {
    assert.equal(validateTerminalChord(chord), null, chord);
    assert.equal(canonicalizeTerminalChord(chord), chord);
  }
  assert.equal(new Set(Object.values(DEFAULT_TERMINAL_KEYBINDINGS)).size, 9);
});

test('chordFromKeyboardEvent builds ordered chords from event.code', () => {
  assert.equal(chordFromKeyboardEvent(ev({ code: 'KeyW', key: 'W', ctrlKey: true, shiftKey: true })), 'Ctrl+Shift+W');
  assert.equal(chordFromKeyboardEvent(ev({ code: 'KeyK', key: 'k', altKey: true, ctrlKey: true })), 'Ctrl+Alt+K');
  assert.equal(chordFromKeyboardEvent(ev({ code: 'ArrowUp', key: 'ArrowUp', altKey: true })), 'Alt+ArrowUp');
  assert.equal(chordFromKeyboardEvent(ev({ code: 'ArrowDown', key: 'ArrowDown', ctrlKey: true })), 'Ctrl+ArrowDown');
  assert.equal(chordFromKeyboardEvent(ev({ code: 'F5', key: 'F5', ctrlKey: true })), 'Ctrl+F5');
  assert.equal(chordFromKeyboardEvent(ev({ code: 'Digit7', key: '&', altKey: true, shiftKey: true })), 'Alt+Shift+7');
  assert.equal(chordFromKeyboardEvent(ev({ code: 'Space', key: ' ', ctrlKey: true })), 'Ctrl+Space');
});

test('Shift+= stays "=" and Shift+- stays "-" (code based, not key based)', () => {
  assert.equal(chordFromKeyboardEvent(ev({ code: 'Equal', key: '+', altKey: true, shiftKey: true })), 'Alt+Shift+=');
  assert.equal(chordFromKeyboardEvent(ev({ code: 'Minus', key: '_', altKey: true, shiftKey: true })), 'Alt+Shift+-');
});

test('punctuation codes map to their characters', () => {
  const cases = { BracketLeft: '[', BracketRight: ']', Backslash: '\\', Semicolon: ';', Quote: "'", Comma: ',', Period: '.', Slash: '/', Backquote: '`' };
  for (const [code, char] of Object.entries(cases)) {
    assert.equal(chordFromKeyboardEvent(ev({ code, key: 'x', ctrlKey: true })), `Ctrl+${char}`, code);
  }
});

test('bare modifier presses return null', () => {
  assert.equal(chordFromKeyboardEvent(ev({ code: 'ShiftLeft', key: 'Shift', shiftKey: true })), null);
  assert.equal(chordFromKeyboardEvent(ev({ code: 'ControlLeft', key: 'Control', ctrlKey: true })), null);
  assert.equal(chordFromKeyboardEvent(ev({ code: 'AltRight', key: 'Alt', altKey: true })), null);
  assert.equal(chordFromKeyboardEvent(ev({ code: 'MetaLeft', key: 'Meta', metaKey: true })), null);
});

test('numpad and unknown codes fall back to the single-character key, else null', () => {
  assert.equal(chordFromKeyboardEvent(ev({ code: 'Numpad1', key: '1', ctrlKey: true })), 'Ctrl+1');
  assert.equal(chordFromKeyboardEvent(ev({ code: 'IntlBackslash', key: 'q', ctrlKey: true })), 'Ctrl+Q');
  assert.equal(chordFromKeyboardEvent(ev({ code: 'Unidentified', key: 'Dead', ctrlKey: true })), null);
});

test('canonicalizeTerminalChord normalizes case, order and spacing; rejects garbage', () => {
  assert.equal(canonicalizeTerminalChord('ctrl+shift+w'), 'Ctrl+Shift+W');
  assert.equal(canonicalizeTerminalChord('shift+alt+ctrl+w'), 'Ctrl+Alt+Shift+W');
  assert.equal(canonicalizeTerminalChord('alt+arrowup'), 'Alt+ArrowUp');
  assert.equal(canonicalizeTerminalChord(' Ctrl + f5 '), 'Ctrl+F5');
  assert.equal(canonicalizeTerminalChord('Alt+Shift+='), 'Alt+Shift+=');
  assert.equal(canonicalizeTerminalChord(''), null);
  assert.equal(canonicalizeTerminalChord('Ctrl+'), null);
  assert.equal(canonicalizeTerminalChord('Ctrl+Alt+Nonsense'), null);
  assert.equal(canonicalizeTerminalChord('Ctrl+A+B'), null);
});

test('validateTerminalChord requires Ctrl or Alt, one key, no Meta, not reserved', () => {
  assert.equal(validateTerminalChord('Ctrl+K'), null);
  assert.equal(validateTerminalChord('Alt+K'), null);
  assert.equal(validateTerminalChord('Alt+Shift+ArrowLeft'), null);
  assert.equal(typeof validateTerminalChord('K'), 'string');
  assert.equal(typeof validateTerminalChord('Shift+K'), 'string');
  assert.equal(typeof validateTerminalChord('Ctrl+Meta+K'), 'string');
  assert.equal(typeof validateTerminalChord('Meta+K'), 'string');
  assert.equal(typeof validateTerminalChord('Ctrl+Alt'), 'string');
  assert.equal(typeof validateTerminalChord(''), 'string');
  for (const reserved of ['Ctrl+C', 'Ctrl+V', 'Ctrl+F', 'Ctrl+Shift+C', 'Ctrl+=', 'Ctrl+-', 'Ctrl+0', 'Ctrl+Shift+=']) {
    assert.ok(validateTerminalChord(reserved), `${reserved} is reserved`);
  }
});

test('normalize with no/invalid input returns the defaults', () => {
  for (const input of [undefined, null, 42, 'x', [], {}]) {
    assert.deepEqual({ ...normalizeTerminalKeybindings(input) }, { ...DEFAULT_TERMINAL_KEYBINDINGS });
  }
});

test('normalize applies a valid override (and canonicalizes it)', () => {
  const bindings = normalizeTerminalKeybindings({ splitRight: 'ctrl+shift+k', focusPaneUp: 'Ctrl+Shift+ArrowUp' });
  assert.equal(bindings.splitRight, 'Ctrl+Shift+K');
  assert.equal(bindings.focusPaneUp, 'Ctrl+Shift+ArrowUp');
  assert.equal(bindings.splitDown, DEFAULT_TERMINAL_KEYBINDINGS.splitDown);
});

test('normalize drops unknown ids, invalid chords, reserved chords and non-strings', () => {
  const bindings = normalizeTerminalKeybindings({
    bogus: 'Ctrl+K', splitRight: 'K', splitDown: 'Ctrl+C', closePane: 7, focusPaneLeft: 'Ctrl+Meta+K', focusPaneRight: 'garbage'
  });
  assert.deepEqual({ ...bindings }, { ...DEFAULT_TERMINAL_KEYBINDINGS });
  assert.equal('bogus' in bindings, false);
});

test("normalize keeps '' as an explicit unbind", () => {
  const bindings = normalizeTerminalKeybindings({ closePane: '' });
  assert.equal(bindings.closePane, '');
  assert.equal(terminalKeybindingForChord(bindings, 'Ctrl+Shift+W'), null);
});

test('an override colliding with another id default loses and reverts to its own default', () => {
  const bindings = normalizeTerminalKeybindings({ focusPaneLeft: 'Alt+ArrowRight' });
  assert.equal(bindings.focusPaneLeft, DEFAULT_TERMINAL_KEYBINDINGS.focusPaneLeft);
  assert.equal(bindings.focusPaneRight, 'Alt+ArrowRight');
});

test('two overrides with the same chord: the earlier definition keeps it, the later reverts', () => {
  const bindings = normalizeTerminalKeybindings({ splitRight: 'Ctrl+Shift+K', splitDown: 'Ctrl+Shift+K' });
  assert.equal(bindings.splitRight, 'Ctrl+Shift+K');
  assert.equal(bindings.splitDown, DEFAULT_TERMINAL_KEYBINDINGS.splitDown);
});

test('result never contains two ids with the same non-empty chord', () => {
  const bindings = normalizeTerminalKeybindings({ splitRight: 'Ctrl+K', splitDown: 'Ctrl+K', closePane: 'Alt+Shift+-' });
  const chords = Object.values(bindings).filter(Boolean);
  assert.equal(new Set(chords).size, chords.length);
  assert.equal(bindings.splitRight, 'Ctrl+K');
});

test('terminalKeybindingOverrides returns only entries that differ from defaults', () => {
  assert.deepEqual(terminalKeybindingOverrides({ ...DEFAULT_TERMINAL_KEYBINDINGS }), {});
  assert.deepEqual(
    terminalKeybindingOverrides({ ...DEFAULT_TERMINAL_KEYBINDINGS, closePane: 'Ctrl+Shift+Q', nextCommand: '' }),
    { closePane: 'Ctrl+Shift+Q', nextCommand: '' }
  );
});

test('overrides round-trip through normalize', () => {
  const overrides = { splitRight: 'Ctrl+Shift+K', previousCommand: '' };
  const bindings = normalizeTerminalKeybindings(overrides);
  assert.deepEqual(terminalKeybindingOverrides(bindings), overrides);
});

test('terminalKeybindingForChord finds the bound id or null', () => {
  assert.equal(terminalKeybindingForChord(DEFAULT_TERMINAL_KEYBINDINGS, 'Alt+ArrowUp'), 'focusPaneUp');
  assert.equal(terminalKeybindingForChord(DEFAULT_TERMINAL_KEYBINDINGS, 'Ctrl+ArrowUp'), 'previousCommand');
  assert.equal(terminalKeybindingForChord(DEFAULT_TERMINAL_KEYBINDINGS, 'Ctrl+Shift+W'), 'closePane');
  assert.equal(terminalKeybindingForChord(DEFAULT_TERMINAL_KEYBINDINGS, 'Ctrl+Q'), null);
  assert.equal(terminalKeybindingForChord(DEFAULT_TERMINAL_KEYBINDINGS, null), null);
  assert.equal(terminalKeybindingForChord({ ...DEFAULT_TERMINAL_KEYBINDINGS, closePane: '' }, ''), null);
});

test('formatTerminalChord shows arrows as glyphs and passes the rest through', () => {
  assert.equal(formatTerminalChord('Alt+ArrowUp'), 'Alt+↑');
  assert.equal(formatTerminalChord('Alt+ArrowDown'), 'Alt+↓');
  assert.equal(formatTerminalChord('Alt+ArrowLeft'), 'Alt+←');
  assert.equal(formatTerminalChord('Ctrl+ArrowRight'), 'Ctrl+→');
  assert.equal(formatTerminalChord('Alt+Shift+='), 'Alt+Shift+=');
  assert.equal(formatTerminalChord('Ctrl+Shift+W'), 'Ctrl+Shift+W');
  assert.equal(formatTerminalChord(''), '');
});

// ---- handleTerminalKey routing -------------------------------------------------------------------------------

function rig(keybindings = DEFAULT_TERMINAL_KEYBINDINGS, { activePaneId = 'p1', paneId = 'p1' } = {}) {
  const calls = [];
  const rec = (name) => (...args) => { calls.push([name, ...args]); };
  const actions = {
    activePaneId, quickSelectOpen: false, searchOpen: false, keybindings,
    quickSelectTargetForKey: () => undefined, closeQuickSelect: rec('closeQuickSelect'), openQuickSelectTarget: rec('openQuickSelectTarget'),
    openSearch: rec('openSearch'), closeSearch: rec('closeSearch'), zoomFont: rec('zoomFont'),
    focusNextPane: rec('focusNextPane'), focusPaneInDirection: rec('focusPaneInDirection'), runPaneAction: rec('runPaneAction'),
    activatePane: rec('activatePane'), copySelectedCommandOutput: rec('copySelectedCommandOutput')
  };
  const runtime = {
    paneId, currentInputSelectionActive: false, terminal: { hasSelection: () => false }, live: () => true,
    deleteSelectedInput: async () => {}, copySelection: async () => {}, jumpToCommand: rec('jumpToCommand'), paste: async () => {}
  };
  const press = (init) => handleTerminalKey(actions, runtime, ev({ preventDefault() {}, stopPropagation() {}, ...init }));
  return { calls, press };
}
const arrow = (code, mods) => ({ code, key: code, ...mods });

test('Alt+Arrow keys route to directional pane focus and are consumed', () => {
  const r = rig();
  for (const [code, dir] of [['ArrowUp', 'up'], ['ArrowDown', 'down'], ['ArrowLeft', 'left'], ['ArrowRight', 'right']]) {
    assert.equal(r.press(arrow(code, { altKey: true })), false);
    assert.deepEqual(r.calls.at(-1), ['focusPaneInDirection', dir]);
  }
  assert.equal(r.calls.some((c) => c[0] === 'jumpToCommand' || c[0] === 'focusNextPane'), false);
});

test('Ctrl+Arrow Up/Down jump to previous/next command', () => {
  const r = rig();
  assert.equal(r.press(arrow('ArrowUp', { ctrlKey: true })), false);
  assert.deepEqual(r.calls.at(-1), ['jumpToCommand', -1]);
  assert.equal(r.press(arrow('ArrowDown', { ctrlKey: true })), false);
  assert.deepEqual(r.calls.at(-1), ['jumpToCommand', 1]);
});

test('Alt+Up no longer jumps commands when focus-up is its binding', () => {
  const r = rig();
  r.press(arrow('ArrowUp', { altKey: true }));
  assert.equal(r.calls.some((c) => c[0] === 'jumpToCommand'), false);
});

test('a custom remap works and the old chord stops working', () => {
  const bindings = normalizeTerminalKeybindings({ focusPaneUp: 'Ctrl+Shift+K' });
  const r = rig(bindings);
  assert.equal(r.press({ code: 'KeyK', key: 'k', ctrlKey: true, shiftKey: true }), false);
  assert.deepEqual(r.calls.at(-1), ['focusPaneInDirection', 'up']);
  r.calls.length = 0;
  assert.equal(r.press(arrow('ArrowUp', { altKey: true })), true);
  assert.equal(r.calls.some((c) => c[0] === 'focusPaneInDirection'), false);
});

test('an unbound action never fires', () => {
  const r = rig(normalizeTerminalKeybindings({ previousCommand: '' }));
  assert.equal(r.press(arrow('ArrowUp', { ctrlKey: true })), true);
  assert.equal(r.calls.some((c) => c[0] === 'jumpToCommand'), false);
});

test('Ctrl+Shift+W and the split chords run pane actions', () => {
  const r = rig();
  assert.equal(r.press({ code: 'KeyW', key: 'W', ctrlKey: true, shiftKey: true }), false);
  assert.deepEqual(r.calls.at(-1), ['runPaneAction', 'closePane']);
  assert.equal(r.press({ code: 'Equal', key: '+', altKey: true, shiftKey: true }), false);
  assert.deepEqual(r.calls.at(-1), ['runPaneAction', 'splitVertical']);
  assert.equal(r.press({ code: 'Minus', key: '_', altKey: true, shiftKey: true }), false);
  assert.deepEqual(r.calls.at(-1), ['runPaneAction', 'splitHorizontal']);
});

test('keyup of a bound chord does not trigger the action', () => {
  const r = rig();
  r.press({ type: 'keyup', ...arrow('ArrowUp', { altKey: true }) });
  assert.equal(r.calls.some((c) => c[0] === 'focusPaneInDirection'), false);
});

test('directional focus is checked before activating the receiving pane', () => {
  const r = rig(DEFAULT_TERMINAL_KEYBINDINGS, { activePaneId: 'p1', paneId: 'p2' });
  r.press(arrow('ArrowLeft', { altKey: true }));
  assert.deepEqual(r.calls[0], ['focusPaneInDirection', 'left']);
  assert.equal(r.calls.some((c) => c[0] === 'activatePane'), false);
});

test('unbound keys and plain typing pass through', () => {
  const r = rig();
  assert.equal(r.press({ code: 'KeyA', key: 'a' }), true);
  assert.equal(r.press({ code: 'KeyQ', key: 'q', ctrlKey: true }), true);
});

// ---- review follow-ups ---------------------------------------------------------------------------------------

test('validateTerminalChord rejects Ctrl+Alt+<key> (AltGr) with a message; normalize drops such overrides', () => {
  for (const chord of ['Ctrl+Alt+K', 'Ctrl+Alt+Shift+ArrowLeft', 'Ctrl+Alt+7']) {
    assert.equal(typeof validateTerminalChord(chord), 'string', chord);
    assert.ok(validateTerminalChord(chord).length > 0, chord);
  }
  const bindings = normalizeTerminalKeybindings({ splitRight: 'Ctrl+Alt+K', focusPaneUp: 'Ctrl+Alt+ArrowUp' });
  assert.deepEqual({ ...bindings }, { ...DEFAULT_TERMINAL_KEYBINDINGS });
});

test('auto-repeat of destructive chords (close/split) is consumed but runs no action', () => {
  const r = rig();
  const chords = [
    { code: 'KeyW', key: 'W', ctrlKey: true, shiftKey: true },
    { code: 'Equal', key: '+', altKey: true, shiftKey: true },
    { code: 'Minus', key: '_', altKey: true, shiftKey: true }
  ];
  for (const chord of chords) assert.equal(r.press({ ...chord, repeat: true }), false);
  assert.equal(r.calls.some((c) => c[0] === 'runPaneAction'), false);
  // The first (non-repeat) press still acts.
  r.press(chords[0]);
  assert.deepEqual(r.calls.at(-1), ['runPaneAction', 'closePane']);
});

test('auto-repeat of focus and command chords still works', () => {
  const r = rig();
  assert.equal(r.press({ ...arrow('ArrowLeft', { altKey: true }), repeat: true }), false);
  assert.deepEqual(r.calls.at(-1), ['focusPaneInDirection', 'left']);
  assert.equal(r.press({ ...arrow('ArrowUp', { ctrlKey: true }), repeat: true }), false);
  assert.deepEqual(r.calls.at(-1), ['jumpToCommand', -1]);
});

test('keyup of every bound chord passes through without any action', () => {
  const r = rig();
  const keyups = [
    arrow('ArrowUp', { altKey: true }), arrow('ArrowUp', { ctrlKey: true }),
    { code: 'KeyW', key: 'W', ctrlKey: true, shiftKey: true },
    { code: 'Equal', key: '+', altKey: true, shiftKey: true }
  ];
  for (const chord of keyups) {
    assert.equal(r.press({ ...chord, type: 'keyup' }), true);
  }
  assert.deepEqual(r.calls, []);
});

test('keys during IME composition do not run bound actions', () => {
  const r = rig();
  r.press({ ...arrow('ArrowUp', { altKey: true }), isComposing: true });
  r.press({ ...arrow('ArrowUp', { ctrlKey: true }), isComposing: true });
  r.press({ code: 'KeyW', key: 'W', ctrlKey: true, shiftKey: true, isComposing: true });
  assert.deepEqual(r.calls.filter((c) => ['focusPaneInDirection', 'jumpToCommand', 'runPaneAction'].includes(c[0])), []);
});

test('bound focus, command and pane-action chords call preventDefault', () => {
  const chords = [
    arrow('ArrowUp', { altKey: true }), arrow('ArrowDown', { ctrlKey: true }),
    { code: 'KeyW', key: 'W', ctrlKey: true, shiftKey: true }
  ];
  for (const chord of chords) {
    const r = rig();
    let prevented = 0;
    const result = handleTerminalKey(
      { activePaneId: 'p1', quickSelectOpen: false, searchOpen: false, keybindings: DEFAULT_TERMINAL_KEYBINDINGS,
        quickSelectTargetForKey: () => undefined, closeQuickSelect() {}, openQuickSelectTarget() {}, openSearch() {}, closeSearch() {},
        zoomFont() {}, focusNextPane() {}, focusPaneInDirection() {}, runPaneAction() {}, activatePane() {}, copySelectedCommandOutput() {} },
      { paneId: 'p1', currentInputSelectionActive: false, terminal: { hasSelection: () => false }, live: () => true,
        deleteSelectedInput: async () => {}, copySelection: async () => {}, jumpToCommand() {}, paste: async () => {} },
      ev({ ...chord, preventDefault() { prevented += 1; }, stopPropagation() {} })
    );
    assert.equal(result, false);
    assert.ok(prevented >= 1, `${chord.code} must preventDefault`);
    void r;
  }
});
