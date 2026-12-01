import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  DEFAULT_TOP_BAR_CONTROL_ORDER,
  TOP_BAR_CONTROL_NAMES,
  normalizeTopBarControlOrder,
  resolveTopBarControlPointerCaptureTarget,
  resolveTopBarControlPointerRelease,
  shouldSuppressTopBarControlClick,
  topBarControlOrderFromDisplacement
} from '../dist-tests/lib/topBarControls.js';


const order = ['terminal', 'command', 'tray', 'mic', 'sound'];
const rects = order.map((key, index) => ({ key, left: index * 40, width: 40 }));

test('reorders top-bar controls in both directions after crossing control centers', () => {
  assert.deepEqual(
    topBarControlOrderFromDisplacement('terminal', order, rects, 200),
    ['command', 'tray', 'mic', 'sound', 'terminal']
  );
  assert.deepEqual(
    topBarControlOrderFromDisplacement('sound', order, rects, -200),
    ['sound', 'terminal', 'command', 'tray', 'mic']
  );
});

test('keeps order unchanged for missing controls, invalid rects, and movement before a center', () => {
  assert.equal(topBarControlOrderFromDisplacement('missing', order, rects, 80), order);
  assert.equal(topBarControlOrderFromDisplacement('terminal', order, [], 80), order);
  assert.equal(topBarControlOrderFromDisplacement('terminal', order, rects, 39), order);
});

test('normalizes malformed, stale, and duplicate persisted order to all known controls', () => {
  assert.deepEqual(normalizeTopBarControlOrder(null), DEFAULT_TOP_BAR_CONTROL_ORDER);
  assert.deepEqual(normalizeTopBarControlOrder('{bad json'), DEFAULT_TOP_BAR_CONTROL_ORDER);
  // The Process Manager control joined later: it is placed by its own rule (see below), so the legacy
  // duplicate/unknown/missing handling of every other control is asserted with it filtered out.
  const normalized = normalizeTopBarControlOrder(JSON.stringify(['sound', 'sound', 'old', 'tray']));
  assert.deepEqual(normalized.filter((id) => id !== 'processes'), [
    'sound',
    'tray',
    'terminal',
    'command',
    'mic',
    'snip'
  ]);
  assert.equal(normalized.filter((id) => id === 'processes').length, 1);
  assert.deepEqual(normalizeTopBarControlOrder(JSON.stringify({ order })), DEFAULT_TOP_BAR_CONTROL_ORDER);
});

test('suppresses only click released after a real drag', () => {
  assert.deepEqual(resolveTopBarControlPointerRelease('terminal', false), { suppressClickId: null });
  assert.deepEqual(resolveTopBarControlPointerRelease('terminal', true), { suppressClickId: 'terminal' });
  assert.deepEqual(resolveTopBarControlPointerRelease(null, true), { suppressClickId: null });
});

test('pending drag suppression ignores keyboard activation and blocks only the matching pointer click', () => {
  assert.equal(shouldSuppressTopBarControlClick('terminal', 'terminal', { detail: 0 }), false);
  assert.equal(shouldSuppressTopBarControlClick('terminal', 'command', { detail: 1 }), false);
  assert.equal(shouldSuppressTopBarControlClick('terminal', 'terminal', { detail: 1 }), true);
});

test('captures a control pointer on the pressed button so a below-threshold release still clicks it', () => {
  const button = {};
  const wrapper = {
    contains(candidate) {
      return candidate === button;
    }
  };
  const nestedButtonContent = {
    closest(selector) {
      assert.equal(selector, 'button');
      return button;
    }
  };

  assert.equal(resolveTopBarControlPointerCaptureTarget(nestedButtonContent, wrapper), button);
  assert.equal(resolveTopBarControlPointerCaptureTarget(null, wrapper), wrapper);
});

test('the default order places the Process Manager control immediately after the microphone', () => {
  assert.deepEqual(DEFAULT_TOP_BAR_CONTROL_ORDER, ['terminal', 'command', 'tray', 'mic', 'processes', 'sound', 'snip']);
  assert.equal(TOP_BAR_CONTROL_NAMES.processes, 'Process Manager');
  assert.deepEqual(normalizeTopBarControlOrder(null), DEFAULT_TOP_BAR_CONTROL_ORDER);
  assert.deepEqual(normalizeTopBarControlOrder('{bad json'), DEFAULT_TOP_BAR_CONTROL_ORDER);
  assert.deepEqual(normalizeTopBarControlOrder(JSON.stringify(['bogus'])), DEFAULT_TOP_BAR_CONTROL_ORDER);
});

test('a saved order without processes gets it right after mic, not at the end', () => {
  assert.deepEqual(
    normalizeTopBarControlOrder(JSON.stringify(['snip', 'mic', 'terminal', 'command', 'tray', 'sound'])),
    ['snip', 'mic', 'processes', 'terminal', 'command', 'tray', 'sound']
  );
  assert.deepEqual(
    normalizeTopBarControlOrder(JSON.stringify(['snip', 'terminal', 'command', 'tray', 'mic', 'sound'])),
    ['snip', 'terminal', 'command', 'tray', 'mic', 'processes', 'sound']
  );
  assert.deepEqual(
    normalizeTopBarControlOrder(JSON.stringify(['terminal', 'command', 'tray', 'mic', 'sound', 'snip'])),
    DEFAULT_TOP_BAR_CONTROL_ORDER
  );
});

test('a saved order that already holds processes keeps its position and duplicates collapse', () => {
  assert.deepEqual(
    normalizeTopBarControlOrder(JSON.stringify(['processes', 'terminal', 'command', 'tray', 'mic', 'sound', 'snip'])),
    ['processes', 'terminal', 'command', 'tray', 'mic', 'sound', 'snip']
  );
  const deduped = normalizeTopBarControlOrder(JSON.stringify(['sound', 'processes', 'processes', 'mic']));
  assert.equal(deduped.filter((id) => id === 'processes').length, 1);
  assert.deepEqual(deduped.slice(0, 3), ['sound', 'processes', 'mic']);
  assert.equal(deduped.length, DEFAULT_TOP_BAR_CONTROL_ORDER.length);
});

test('reordering moves the processes control like any other control', () => {
  const full = ['terminal', 'command', 'tray', 'mic', 'processes', 'sound', 'snip'];
  const fullRects = full.map((key, index) => ({ key, left: index * 40, width: 40 }));
  assert.deepEqual(
    topBarControlOrderFromDisplacement('processes', full, fullRects, 70),
    ['terminal', 'command', 'tray', 'mic', 'sound', 'processes', 'snip']
  );
  assert.deepEqual(
    topBarControlOrderFromDisplacement('processes', full, fullRects, -70),
    ['terminal', 'command', 'tray', 'processes', 'mic', 'sound', 'snip']
  );
});
