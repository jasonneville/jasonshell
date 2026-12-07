import '../../../src/app.css';
import { mount } from 'svelte';
import StackPopupSurface from '../../../src/components/StackPopupSurface.svelte';
import { emit, ledger, listen, overrides } from '../stack-mouse/bridge';

export { emit, emitTo, invoke, listen } from '../stack-mouse/bridge';

// Deterministic Spread/Details fixture. `?count=N` sets the root file count (default 38 files + 3 folders = 41 entries).
export function getCurrentWindow() {
  return {
    label: 'stack-popup', listen,
    isVisible: async () => true, isFocused: async () => true,
    scaleFactor: async () => devicePixelRatio,
    onDragDropEvent: (handler: Parameters<typeof listen>[1]) => listen('fixture:native-drag', handler),
  };
}
export const getCurrentWebviewWindow = getCurrentWindow;

const root = 'C:\\fixture';
const params = new URLSearchParams(location.search);
const fileCount = Number(params.get('count') ?? 38);
const folders = ['Archive', 'Data', 'Docs'];
const files = Array.from({ length: fileCount }, (_, index) => `${index % 5 === 0 ? 'notes' : 'report'}-${String(index).padStart(4, '0')}.${index % 2 ? 'md' : 'txt'}`);
const inner = ['inner-a.txt', 'inner-b.txt'];
const item = (parent: string, name: string, kind: string, index: number) => ({
  path: `${parent}\\${name}`, name, kind, typeLabel: kind === 'folder' ? 'File folder' : 'File',
  sizeBytes: kind === 'folder' ? null : 100 + index, modifiedAt: null,
  isHidden: false, isReadonly: false, isSystem: false, isSymlink: false, isReparsePoint: false,
});
overrides.set('read_stack_folder', ({ path }) => {
  const items = path === root
    ? [...folders.map((name, i) => item(root, name, 'folder', i)), ...files.map((name, i) => item(root, name, 'file', i))]
    : inner.map((name, i) => item(String(path), name, 'file', i));
  return { path, offset: 0, limit: items.length, total: items.length, hasMore: false, warnings: [], items };
});
overrides.set('start_stack_folder_watch', ({ path }) => ({ watchId: 'fixture-watch', canonicalPath: path }));
for (const command of ['stop_stack_folder_watch', 'begin_stack_popup_focus_loss_hold', 'end_stack_popup_focus_loss_hold', 'open_stack_item', 'hide_stack_popup']) overrides.set(command, () => undefined);
mount(StackPopupSurface, { target: document.querySelector('#surface')! });
Object.assign(window, { fixture: { root, folders, files, ledger, emit } });
