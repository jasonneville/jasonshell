import { EditorView } from '@codemirror/view';
import { Text } from '@codemirror/state';
import { afterEach, expect, it, vi } from 'vitest';
import { createStackTextEditorAdapter } from '../../src/features/stack-browser/stackTextEditorAdapter';
import type { StackTextEditorChange } from '../../src/features/stack-browser/stackEditorDraftTracker';

// Real CodeMirror in jsdom; only text serialization is observed. No native boundary.
const toStringSpies: Array<ReturnType<typeof vi.spyOn>> = [];
function spyOnDocSerialization() {
  const leaf = Object.getPrototypeOf(Text.of(['a']));
  const node = Object.getPrototypeOf(Text.of(Array.from({ length: 500 }, (_, i) => `line ${i}`)));
  for (const proto of new Set([leaf, node])) toStringSpies.push(vi.spyOn(proto, 'toString'));
  return () => toStringSpies.reduce((sum, spy) => sum + spy.mock.calls.length, 0);
}
afterEach(() => { for (const spy of toStringSpies.splice(0)) spy.mockRestore(); document.body.innerHTML = ''; });

function mount(content: string, baseline: () => string = () => content) {
  const parent = document.createElement('div');
  document.body.append(parent);
  const changes: StackTextEditorChange[] = [];
  const adapter = createStackTextEditorAdapter({
    parent, content, path: 'note.txt', fontStack: 'monospace', baseline,
    onChange: (change) => { changes.push(change); }, onDismiss: () => {}
  });
  const view = EditorView.findFromDOM(parent)!;
  return { adapter, view, changes };
}
const big = Array.from({ length: 500 }, (_, i) => `line ${i}`).join('\n');

it('does not serialize the document per keystroke', () => {
  const { view, changes } = mount(big);
  const serialized = spyOnDocSerialization();
  for (let i = 0; i < 20; i += 1) view.dispatch({ changes: { from: 0, insert: 'x' } });
  expect(serialized()).toBe(0);
  expect(changes).toHaveLength(20);
  expect(changes.at(-1)).toMatchObject({ dirty: true, lines: 500, length: big.length + 20 });
});

it('materializes text only when asked and memoizes it per snapshot', () => {
  const { view, changes } = mount(big);
  view.dispatch({ changes: { from: 0, insert: 'x' } });
  const serialized = spyOnDocSerialization();
  const change = changes.at(-1)!;
  expect(change.text()).toBe(`x${big}`);
  const afterFirst = serialized();
  expect(change.text()).toBe(`x${big}`);
  expect(serialized()).toBe(afterFirst);
});

it('keeps dirty identical to a string comparison, including edit then revert', () => {
  const { view, changes } = mount('abc');
  view.dispatch({ changes: { from: 0, to: 1, insert: 'x' } });
  expect(changes.at(-1)!.dirty).toBe(true);
  view.dispatch({ changes: { from: 0, to: 1, insert: 'a' } });
  expect(changes.at(-1)!.dirty).toBe(false);
});

it('follows a baseline that moves after save', () => {
  let baseline = 'abc';
  const { view, changes } = mount('abc', () => baseline);
  view.dispatch({ changes: { from: 3, insert: 'd' } });
  expect(changes.at(-1)!.dirty).toBe(true);
  baseline = 'abcd';
  view.dispatch({ changes: { from: 4, insert: 'e' } });
  expect(changes.at(-1)!.dirty).toBe(true);
  view.dispatch({ changes: { from: 4, to: 5 } });
  expect(changes.at(-1)!.dirty).toBe(false);
});

it('treats a CRLF baseline as dirty after any edit, like the legacy string comparison', () => {
  const { view, changes } = mount('a\r\nb');
  view.dispatch({ changes: { from: 0, insert: 'z' } });
  view.dispatch({ changes: { from: 0, to: 1 } });
  expect(changes.at(-1)!.dirty).toBe(true);
});

it('does not fire for selection-only transactions', () => {
  const { view, changes } = mount('abc');
  view.dispatch({ selection: { anchor: 2 } });
  expect(changes).toHaveLength(0);
});
