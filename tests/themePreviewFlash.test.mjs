import assert from 'node:assert/strict';
import test from 'node:test';
import { getThemePaletteColorLayers, setThemePaletteColor, THEME_PALETTE_TOKENS } from '../dist-tests/lib/themePalette.js';
import { getSavedThemeState } from '../dist-tests/lib/themes.js';
import { createThemeEditor, getThemePreviewStatus } from '../dist-tests/lib/themePreview.js';
import { themePreviewEnvironment } from './support/themePreviewEnvironment.mjs';

// Theme editor "Locate" flash: transient highlight of one token through the normal preview packet path.
const ACCENT = '--js-color-accent';
const TEXT = '--js-color-text';
const MAGENTA = /^#ff00ff(?:ff)?$/i;
const LIME = /^#00ff66(?:ff)?$/i;
const HIGHLIGHT = /^#(?:ff00ff|00ff66)/i;
const previews = env => env.channel.sent.filter(packet => packet.type === 'preview');
const lastPalette = env => previews(env).at(-1).theme.palette;
const lastAccent = env => lastPalette(env)[ACCENT];
function open(t) {
  const env = themePreviewEnvironment(t);
  const editor = createThemeEditor('nord');
  const real = editor.getDraft().palette[ACCENT];
  env.channel.sent.length = 0;
  return { env, editor, real };
}

test('flash pulses the patched token through packets and applied theme, alternating every 300ms, then restores the draft', t => {
  const { env, editor, real } = open(t);
  editor.flash(ACCENT);
  assert.match(lastAccent(env), MAGENTA);
  assert.match(env.properties.get('--js-custom-color-accent'), MAGENTA);
  t.mock.timers.tick(299);
  assert.match(lastAccent(env), MAGENTA, 'still the first color just before 300ms');
  t.mock.timers.tick(1);
  assert.match(lastAccent(env), LIME);
  t.mock.timers.tick(300);
  assert.match(lastAccent(env), MAGENTA);
  t.mock.timers.tick(300);
  assert.match(lastAccent(env), LIME);
  t.mock.timers.tick(3000);
  assert.equal(lastAccent(env), real);
  assert.equal(env.properties.get('--js-custom-color-accent'), real);
  const settled = previews(env).length;
  t.mock.timers.tick(5000);
  assert.equal(previews(env).length, settled, 'no packets after the flash finished');
  const revisions = previews(env).map(packet => packet.revision);
  assert.deepEqual(revisions, [...revisions].sort((a, b) => a - b));
  assert.equal(new Set(revisions).size, revisions.length, 'every frame bumps the revision');
});

test('flash honours durationMs and defaults to 2400ms', t => {
  const { env, editor, real } = open(t);
  editor.flash(ACCENT, { durationMs: 900 });
  t.mock.timers.tick(899);
  assert.notEqual(lastAccent(env), real);
  t.mock.timers.tick(2);
  assert.equal(lastAccent(env), real);
  editor.flash(ACCENT);
  t.mock.timers.tick(2399);
  assert.notEqual(lastAccent(env), real);
  t.mock.timers.tick(2);
  assert.equal(lastAccent(env), real);
});

test('reducedMotion keeps a solid magenta for the duration without alternating', t => {
  const { env, editor, real } = open(t);
  editor.flash(ACCENT, { reducedMotion: true });
  for (let elapsed = 0; elapsed < 2400; elapsed += 300) {
    assert.match(lastAccent(env), MAGENTA);
    t.mock.timers.tick(300);
  }
  assert.ok(previews(env).every(packet => !LIME.test(packet.theme.palette[ACCENT])));
  t.mock.timers.tick(300);
  assert.equal(lastAccent(env), real);
});

test('flash never changes getDraft, isDirty or later edits', t => {
  const { editor, real } = open(t);
  const before = JSON.stringify(editor.getDraft());
  editor.flash(ACCENT);
  assert.equal(JSON.stringify(editor.getDraft()), before);
  assert.equal(editor.isDirty(), false);
  t.mock.timers.tick(300);
  assert.equal(editor.getDraft().palette[ACCENT], real);
  const draft = editor.getDraft();
  editor.update({ ...draft, palette: setThemePaletteColor(draft.palette, TEXT, '#123456') });
  assert.equal(editor.isDirty(), true);
  assert.equal(editor.getDraft().palette[ACCENT], real);
});

test('save after flash persists the real color, never the highlight, and stops packets', async t => {
  const { env, editor, real } = open(t);
  const draft = editor.getDraft();
  editor.update({ ...draft, label: 'Flash saved' });
  editor.flash(ACCENT);
  assert.match(lastAccent(env), MAGENTA);
  await editor.save();
  const saved = getSavedThemeState().customThemes.find(theme => theme.label === 'Flash saved');
  assert.ok(saved, 'theme persisted');
  assert.equal(saved.palette[ACCENT], real);
  assert.doesNotMatch(JSON.stringify(saved), HIGHLIGHT);
  const count = env.channel.sent.length;
  t.mock.timers.tick(5000);
  assert.equal(env.channel.sent.length, count, 'no packets after save closed the editor');
});

test('a new flash cancels the previous one', t => {
  const { env, editor } = open(t);
  const realText = editor.getDraft().palette[TEXT];
  editor.flash(ACCENT);
  t.mock.timers.tick(300);
  editor.flash(TEXT);
  assert.match(lastPalette(env)[TEXT], MAGENTA);
  assert.doesNotMatch(lastAccent(env), HIGHLIGHT, 'previous token is back to its real color');
  t.mock.timers.tick(300);
  assert.doesNotMatch(lastAccent(env), HIGHLIGHT);
  assert.match(lastPalette(env)[TEXT], LIME);
  t.mock.timers.tick(5000);
  assert.equal(lastPalette(env)[TEXT], realText);
});

test('stopFlash, update and reset stop the pulse and restore the real draft', async t => {
  const stops = {
    stopFlash: editor => editor.stopFlash(),
    update: editor => { const draft = editor.getDraft(); editor.update({ ...draft, label: 'Renamed' }); },
    reset: editor => editor.reset()
  };
  for (const [name, stop] of Object.entries(stops)) {
    await t.test(name, st => {
      const { env, editor, real } = open(st);
      editor.flash(ACCENT);
      st.mock.timers.tick(300);
      stop(editor);
      assert.equal(lastAccent(env), real);
      const count = previews(env).length;
      st.mock.timers.tick(5000);
      assert.equal(previews(env).length, count, 'timers cleared');
      editor.cancel();
    });
  }
});

test('cancel and dispose stop the pulse and send nothing afterwards', async t => {
  const closers = { cancel: editor => editor.cancel(), dispose: editor => editor.dispose() };
  for (const [name, close] of Object.entries(closers)) {
    await t.test(name, st => {
      const { env, editor } = open(st);
      editor.flash(ACCENT);
      st.mock.timers.tick(300);
      close(editor);
      const count = env.channel.sent.length;
      st.mock.timers.tick(5000);
      assert.equal(env.channel.sent.length, count, 'no packets after close');
      assert.equal(getThemePreviewStatus().active, false);
    });
  }
});

test('flash after close is rejected without packets', t => {
  const { env, editor } = open(t);
  editor.cancel();
  env.channel.sent.length = 0;
  assert.throws(() => editor.flash(ACCENT), /no longer active/);
  assert.equal(env.channel.sent.length, 0);
});

test('unknown token throws and sends nothing', t => {
  const { env, editor } = open(t);
  assert.throws(() => editor.flash('--js-not-a-token'), /Unknown editable token/);
  assert.throws(() => editor.flash('color'), /Unknown editable token/);
  assert.equal(env.channel.sent.length, 0);
  t.mock.timers.tick(5000);
  assert.equal(env.channel.sent.length, 0);
});

test('composite tokens flash only color layers and keep geometry', t => {
  const { env, editor } = open(t);
  const composites = THEME_PALETTE_TOKENS.filter(token => /^--js-(?:shadow-|focus-ring|inset-highlight)/.test(token));
  assert.ok(composites.length > 0);
  for (const token of composites) {
    const real = editor.getDraft().palette;
    env.channel.sent.length = 0;
    editor.flash(token);
    const patched = lastPalette(env);
    const layers = getThemePaletteColorLayers(patched, token);
    assert.equal(layers.length, getThemePaletteColorLayers(real, token).length);
    for (const layer of layers) assert.match(layer, MAGENTA, token);
    let expected = real;
    for (let index = 0; index < layers.length; index++) expected = setThemePaletteColor(expected, token, '#ff00ff', undefined, index);
    assert.equal(patched[token], expected[token], `${token} geometry preserved`);
    for (const other of THEME_PALETTE_TOKENS) if (other !== token) assert.equal(patched[other], real[other], `${other} untouched`);
    editor.stopFlash();
    assert.equal(lastPalette(env)[token], real[token]);
  }
});

test('update that throws mid-flash (invalid palette or changed baseline) leaves the real draft applied and no live timers', async t => {
  const cases = {
    invalidPalette: draft => ({ ...draft, palette: { ...draft.palette, [ACCENT]: 'url(https://invalid.example/)' } }),
    changedBaseline: draft => ({ ...draft, startingPalette: { ...draft.startingPalette, [ACCENT]: '#010203' } })
  };
  for (const [name, bad] of Object.entries(cases)) {
    await t.test(name, st => {
      const { env, editor, real } = open(st);
      editor.flash(ACCENT);
      st.mock.timers.tick(300);
      assert.throws(() => editor.update(bad(editor.getDraft())));
      assert.equal(lastAccent(env), real, 'last packet is the real draft, not a highlight');
      assert.equal(env.properties.get('--js-custom-color-accent'), real, 'applied theme is real');
      const count = previews(env).length;
      st.mock.timers.tick(5000);
      assert.equal(previews(env).length, count, 'no live timers');
      assert.equal(editor.getDraft().palette[ACCENT], real);
      editor.cancel();
    });
  }
});

test('flash during an in-flight save throws and sends nothing', async t => {
  const { env, editor } = open(t);
  const release = env.holdSaves();
  const draft = editor.getDraft();
  editor.update({ ...draft, label: 'In flight' });
  const saving = editor.save();
  await Promise.resolve();
  env.channel.sent.length = 0;
  assert.throws(() => editor.flash(ACCENT), /save in progress/i);
  assert.equal(env.channel.sent.length, 0);
  t.mock.timers.tick(5000);
  assert.equal(env.channel.sent.length, 0);
  release();
  await saving;
});
