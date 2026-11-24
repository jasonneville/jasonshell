// Stateful in-memory Tauri boundary for StackPopupSurface behaviour tests (tests/components/stack-popup-*.test.ts).
// Mocks only @tauri-apps/api core/event/window. The fake filesystem answers the real command names so tests assert
// the IPC ledger (command + args) and visible rows, never component internals. Event delivery is routed through one
// bus, so it reaches the component whether it listens via global `listen` or the current window's `listen`.
export type Args = Record<string, unknown>;
export type Handler = (args: Args) => unknown;
type Listener = (event: { payload: unknown }) => void;
type NodeKind = 'folder' | 'file';
export type FsNode = { name: string; kind: NodeKind; size?: number };

export const root = 'C:\\fx';
export const ledger: { command: string; args: Args }[] = [];
export const overrides = new Map<string, Handler>();
export const listeners = new Map<string, Set<Listener>>();
export const windowState = { visible: true, dropHandler: null as null | ((event: { payload: unknown }) => void), requestId: 0 };
export const fs = new Map<string, FsNode[]>();
export const clipboard = { paths: [] as string[], cut: false };
export const meta = { watch: 0, undo: 0, pins: [] as { path: string; label: string }[] };

export function join(parent: string, name: string) { return `${parent}\\${name}`; }
export function setFolder(path: string, nodes: Array<[string, NodeKind] | [string, NodeKind, number]>) {
  fs.set(path, nodes.map(([name, kind, size]) => ({ name, kind, size })));
  for (const [name, kind] of nodes) if (kind === 'folder' && !fs.has(join(path, name))) fs.set(join(path, name), []);
}
export function toItem(parent: string, node: FsNode) {
  return {
    path: join(parent, node.name), name: node.name, kind: node.kind, typeLabel: node.kind === 'folder' ? 'File folder' : 'File',
    sizeBytes: node.kind === 'file' ? node.size ?? 8 : null, modifiedAt: null,
    isHidden: false, isReadonly: false, isSystem: false, isSymlink: false, isReparsePoint: false
  };
}
export function parentOf(path: string) { const i = path.lastIndexOf('\\'); return i < 0 ? '' : path.slice(0, i); }
export function baseOf(path: string) { return path.slice(path.lastIndexOf('\\') + 1); }
function removeNode(path: string) {
  const list = fs.get(parentOf(path)); if (!list) return null;
  const at = list.findIndex((node) => node.name === baseOf(path)); if (at < 0) return null;
  return list.splice(at, 1)[0];
}
function page(path: string, args: Args) {
  const all = (fs.get(path) ?? []).map((node) => toItem(path, node));
  const offset = Number(args.offset ?? 0); const limit = Number(args.limit ?? all.length);
  const items = all.slice(offset, offset + limit);
  return { path, offset, limit: items.length || limit, total: all.length, hasMore: offset + items.length < all.length, warnings: [], items, sessionId: 'fx-session' };
}

export function resetHarness() {
  ledger.length = 0; overrides.clear(); listeners.clear(); fs.clear();
  windowState.visible = true; windowState.dropHandler = null; windowState.requestId = 0;
  clipboard.paths = []; clipboard.cut = false; meta.watch = 0; meta.undo = 0; meta.pins = [];
}
export const calls = (command: string) => ledger.filter((entry) => entry.command === command);
export const argsOf = (command: string) => calls(command).map((entry) => entry.args);
export function deferred<T>() {
  let resolve!: (value: T) => void; let reject!: (error: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
}

export function listen(event: string, handler: Listener) {
  const set = listeners.get(event) ?? new Set<Listener>(); set.add(handler); listeners.set(event, set);
  return Promise.resolve(() => { set.delete(handler); });
}
export async function emit(event: string, payload?: unknown) { for (const handler of [...(listeners.get(event) ?? [])]) handler({ payload }); }
export async function emitTo(_target: unknown, event: string, payload?: unknown) { await emit(event, payload); }
export function getCurrentWindow() {
  return {
    label: 'stack-popup', listen, isVisible: async () => windowState.visible, isFocused: async () => false,
    onFocusChanged: (handler: Listener) => listen('tauri://focus-changed', handler),
    onDestroyed: (handler: Listener) => listen('tauri://destroyed', handler),
    onDragDropEvent: async (handler: (event: { payload: unknown }) => void) => { windowState.dropHandler = handler; return () => { windowState.dropHandler = null; }; }
  };
}
export const nativeDrop = (paths: string[]) => windowState.dropHandler?.({ payload: { type: 'drop', paths, position: { x: 1, y: 1 } } });

const defaults: Record<string, Handler> = {
  get_stack_popup_request: () => ({ path: root, requestId: `fx-${++windowState.requestId}` }),
  read_stack_folder: (args) => page(String(args.path), args),
  load_shell_settings: () => ({ stackBrowser: { terminalProfile: 'windowsTerminal' } }),
  resolve_stack_item_icons: () => ({ items: [], cacheHits: 0, cacheMisses: 0 }),
  suggest_stack_paths: () => [], list_pinned_stack_folders: () => meta.pins,
  get_stack_git_context: () => null, get_stack_git_summary: () => null, get_stack_git_metadata: () => null, get_stack_git_status: () => null,
  start_stack_folder_watch: ({ path }) => ({ watchId: `watch-${++meta.watch}`, canonicalPath: String(path) }),
  stop_stack_folder_watch: () => undefined,
  begin_stack_popup_focus_loss_hold: () => undefined, end_stack_popup_focus_loss_hold: () => undefined,
  hide_stack_popup: () => undefined, toggle_stack_popup: () => null,
  copy_stack_items: ({ paths }) => { clipboard.paths = paths as string[]; clipboard.cut = false; },
  cut_stack_items: ({ paths }) => { clipboard.paths = paths as string[]; clipboard.cut = true; },
  paste_stack_items: ({ destination }) => {
    const dest = String(destination); const moved: string[] = [];
    for (const source of clipboard.paths) {
      const node = clipboard.cut ? removeNode(source) : (fs.get(parentOf(source)) ?? []).find((n) => n.name === baseOf(source));
      if (!node) continue;
      let name = node.name; const list = fs.get(dest) ?? []; fs.set(dest, list);
      while (list.some((n) => n.name === name)) name = `${name} - Copy`;
      list.push({ ...node, name }); if (node.kind === 'folder' && !fs.has(join(dest, name))) fs.set(join(dest, name), []);
      moved.push(join(dest, name));
    }
    const undoMoveId = clipboard.cut ? `undo-${++meta.undo}` : null;
    return { pasted: moved, failures: [], undoMoveId };
  },
  new_stack_folder: ({ parent, name }) => { const list = fs.get(String(parent)) ?? []; list.push({ name: String(name), kind: 'folder' }); fs.set(String(parent), list); fs.set(join(String(parent), String(name)), []); return toItem(String(parent), { name: String(name), kind: 'folder' }); },
  new_stack_text_file: ({ parent }) => { const list = fs.get(String(parent)) ?? []; const node: FsNode = { name: 'New Text Document.txt', kind: 'file', size: 0 }; list.push(node); fs.set(String(parent), list); return toItem(String(parent), node); },
  rename_stack_item: ({ path, newName }) => { const node = (fs.get(parentOf(String(path))) ?? []).find((n) => n.name === baseOf(String(path))); if (!node) throw new Error('missing'); node.name = String(newName); return toItem(parentOf(String(path)), node); },
  delete_stack_items: ({ paths }) => { let deleted = 0; for (const path of paths as string[]) if (removeNode(path)) deleted += 1; return { deleted, failures: [], undoMoveId: `undo-${++meta.undo}` }; },
  undo_stack_move: () => ({ moved: 1, failures: [] }),
  pin_stack_folder: ({ path }) => { meta.pins.push({ path: String(path), label: baseOf(String(path)) }); return meta.pins; },
  reveal_stack_item: () => undefined, show_stack_item_properties: () => undefined, open_stack_item: () => undefined,
  open_stack_terminal_here: () => undefined, open_stack_folder_in_vscode: () => undefined,
  list_stack_open_with_candidates: () => [], resize_stack_popup: ({ width, height }) => ({ width, height })
};
export async function invoke<T>(command: string, args: Args = {}): Promise<T> {
  ledger.push({ command, args });
  const handler = overrides.get(command) ?? defaults[command];
  if (!handler) throw new Error(`Stack harness refuses unconfigured command: ${command}`);
  return await handler(args) as T;
}
export class Channel { onmessage = (_: unknown) => {}; }
