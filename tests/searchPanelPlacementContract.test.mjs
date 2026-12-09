import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = readFileSync('src-tauri/src/search_panel.rs', 'utf8');

function command(name, nextName) {
  const start = source.indexOf(`pub fn ${name}(`);
  const end = nextName ? source.indexOf(`pub fn ${nextName}(`, start) : source.length;
  assert.ok(start >= 0 && end > start, `${name} command boundary exists`);
  return source.slice(start, end);
}

// Static call-path evidence only: these tests do not observe a native window. Geometry itself is pinned by
// src-tauri/tests/panel_geometry_math.rs (search eye line, work-area centre) and panel_geometry_wiring.rs.
test('centered show places through panel_geometry (work-area centre, eye line) before show/focus and marks the panel centered', () => {
  const show = command('show_centered_search_panel', 'hide_search_panel');
  assert.match(show, /panel_geometry::place\(\s*&?panel,\s*(panel_geometry::)?Anchor::WorkAreaCenter\s*\)/);
  assert.match(show, /SEARCH_CENTERED\s*\.store\(\s*true/, 'the centered flag is set so set_panel_geometry accepts this panel');
  const place = show.indexOf('panel_geometry::place(');
  const visible = show.indexOf('.show()');
  const focus = show.indexOf('.set_focus()');
  assert.ok(place >= 0 && place < visible && visible < focus, 'place -> show -> focus');
  assert.doesNotMatch(show, /centered_search_panel_position\(|bounded_centered_search_size|logical_size/, 'the old caller-supplied size and ad-hoc centring are gone');
});

test('the centered request no longer carries a size', () => {
  const request = source.match(/struct CenteredSearchPanelRequest\s*\{[^}]*\}/)?.[0] ?? '';
  assert.ok(request, 'CenteredSearchPanelRequest exists');
  assert.doesNotMatch(request, /width|height/);
});

test('anchored show retains control-edge placement, clears the centered flag and has no chrome placement', () => {
  const show = command('show_search_panel', 'show_centered_search_panel');
  assert.match(show, /let panel_x = anchored_panel_x\(/);
  assert.match(show, /let panel_y = top_position\.y \+ top_size\.height as i32 \+ SEARCH_PANEL_MARGIN_PHYSICAL/);
  assert.match(show, /SEARCH_CENTERED\s*\.store\(\s*false/);
  assert.doesNotMatch(show, /centered_search_panel_position\(|panel_geometry::place\(/);
});

test('the old live-resize command and size commit are gone', () => {
  assert.doesNotMatch(source, /fn resize_search_panel|fn commit_panel_size|bounded_centered_search_size/);
});
