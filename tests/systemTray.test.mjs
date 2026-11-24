import assert from 'node:assert/strict';
import { test } from 'node:test';
import { normalizeTrayIcons, trayClickRequest } from '../dist-tests/lib/systemTray.js';

const url = (digit) => `http://icon.localhost/${digit.repeat(32)}`;

test('normalizes tray icons with stable labels and an empty URL when there is no icon', () => {
  assert.deepEqual(normalizeTrayIcons([
    { id: '100:1', commandId: 1, index: 0, label: '  ', iconUrl: '' },
    { id: '100:2', commandId: 2, index: 1, label: 'Network', iconUrl: url('a'), hasNativeIcon: true }
  ]), [
    { id: '100:1', commandId: 1, index: 0, label: 'Notification area icon 1', iconUrl: '', hasNativeIcon: false },
    { id: '100:2', commandId: 2, index: 1, label: 'Network', iconUrl: url('a'), hasNativeIcon: true }
  ]);
});

test('treats placeholder-only tray snapshots as fallback glyphs', () => {
  assert.deepEqual(normalizeTrayIcons([
    { id: '100:1', commandId: 1, index: 0, label: 'Volume', iconUrl: '', hasNativeIcon: false },
    { id: '100:2', commandId: 2, index: 1, label: 'Broken native flag', iconUrl: '', hasNativeIcon: true }
  ]), [
    { id: '100:1', commandId: 1, index: 0, label: 'Volume', iconUrl: '', hasNativeIcon: false },
    { id: '100:2', commandId: 2, index: 1, label: 'Broken native flag', iconUrl: '', hasNativeIcon: false }
  ]);
});

test('drops anything that is not an icon-protocol URL, including stale data URLs', () => {
  const [stale, foreign, upper] = normalizeTrayIcons([
    { id: 'a', commandId: 1, index: 0, label: 'Stale', iconUrl: 'data:image/png;base64,AAAA', hasNativeIcon: true },
    { id: 'b', commandId: 2, index: 1, label: 'Foreign', iconUrl: 'https://example.com/x.png', hasNativeIcon: true },
    { id: 'c', commandId: 3, index: 2, label: 'Case', iconUrl: `http://icon.localhost/${'A'.repeat(32)}`, hasNativeIcon: true }
  ]);
  for (const icon of [stale, foreign, upper]) {
    assert.equal(icon.iconUrl, '');
    assert.equal(icon.hasNativeIcon, false);
  }
});

test('drops duplicate tray ids from snapshots', () => {
  assert.deepEqual(normalizeTrayIcons([
    { id: '100:1', commandId: 1, index: 0, label: 'One', iconUrl: url('a') },
    { id: '100:1', commandId: 1, index: 1, label: 'Duplicate', iconUrl: url('b') }
  ]), [
    { id: '100:1', commandId: 1, index: 0, label: 'One', iconUrl: url('a'), hasNativeIcon: false }
  ]);
});

test('preserves app and overflow tray entries when source-qualified ids differ', () => {
  assert.deepEqual(normalizeTrayIcons([
    { id: 'tray-notify:100:7', commandId: 7, index: 0, label: 'Steam', iconUrl: url('1'), hasNativeIcon: true },
    { id: 'overflow:200:7', commandId: 7, index: 0, label: 'Steam', iconUrl: url('2'), hasNativeIcon: true },
    { id: 'tray-notify:100:8', commandId: 8, index: 1, label: 'Volume', iconUrl: url('3'), hasNativeIcon: true }
  ]), [
    { id: 'tray-notify:100:7', commandId: 7, index: 0, label: 'Steam', iconUrl: url('1'), hasNativeIcon: true },
    { id: 'overflow:200:7', commandId: 7, index: 0, label: 'Steam', iconUrl: url('2'), hasNativeIcon: true },
    { id: 'tray-notify:100:8', commandId: 8, index: 1, label: 'Volume', iconUrl: url('3'), hasNativeIcon: true }
  ]);
});

test('serializes tray click request payloads for backend relay', () => {
  assert.deepEqual(trayClickRequest('100:1', 'left'), { id: '100:1', button: 'left' });
  assert.deepEqual(trayClickRequest('100:1', 'right'), { id: '100:1', button: 'right' });
});
