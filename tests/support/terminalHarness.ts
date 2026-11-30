// Shared harness for terminal-panel component characterization tests (item 8b, lane "terminal").
//
// Mocks live at the @tauri-apps/api boundary (core.invoke, event.listen/emit, window/webviewWindow) and at the
// xterm package boundary. Event delivery works no matter which listen() flavour the component uses.
//
// TRANSPORT SEAM: the output transport is a per-session Tauri Channel of raw frames (see
// src/features/terminal/terminalFrames.ts). `attach_stack_terminal_session` hands the mocked backend the
// channel the pane created; tests push output through `deliverOutput` / `deliverOutputAt` / `deliverCwd` /
// `deliverExit`, which encode real frames and call `channel.onmessage` exactly as Tauri would.
import { tick } from 'svelte';
import { vi, expect } from 'vitest';
import { render, type RenderResult } from '@testing-library/svelte';
import { tauriMocks } from '../components/setup';
import { encodeTerminalFrame } from '../../src/features/terminal/terminalFrames';

const hoisted = vi.hoisted(() => ({ instances: [] as any[], searchAddons: [] as any[], fitAddons: [] as any[] }));
export const xterms = hoisted;

vi.mock('@tauri-apps/api/webviewWindow', () => ({
  getCurrentWebviewWindow: () => ({ listen: tauriMocks().listen, label: 'terminal-panel' })
}));
vi.mock('@xterm/xterm', () => ({ Terminal: class {
  element: HTMLDivElement | null = null;
  options: Record<string, any>;
  cols = 80;
  rows = 24;
  lines: string[] = [];
  selection = '';
  written: string[] = [];
  disposed = false;
  keyHandler: ((event: any) => boolean) | null = null;
  oscHandlers = new Map<number, (data: string) => boolean>();
  writeParsedHandlers = new Set<() => void>();
  data: (value: string) => void = () => {};
  buffer = { active: { baseY: 0, cursorY: 0, cursorX: 0, get length() { return 0; }, getLine: (_: number) => undefined as any } };
  parser = { registerOscHandler: vi.fn((id: number, handler: (data: string) => boolean) => { this.oscHandlers.set(id, handler); return { dispose: vi.fn(() => { this.oscHandlers.delete(id); }) }; }) };
  write = vi.fn((input: string | Uint8Array, done?: () => void) => { const value = typeof input === 'string' ? input : new TextDecoder().decode(input); this.written.push(value); if (this.element) this.element.textContent += value; done?.(); for (const handler of [...this.writeParsedHandlers]) handler(); });
  focus = vi.fn(() => this.element?.focus());
  select = vi.fn((_col: number, _row: number, length: number) => { this.selection = 'x'.repeat(length); });
  clearSelection = vi.fn(() => { this.selection = ''; });
  scrollToLine = vi.fn();
  clear = vi.fn();
  scrollToBottom = vi.fn();
  refresh = vi.fn();
  dispose = vi.fn(() => { this.disposed = true; this.element?.remove(); });
  constructor(options: Record<string, unknown>) {
    this.options = options;
    const self = this;
    this.buffer = { active: { baseY: 0, cursorY: 0, cursorX: 0,
      get length() { return self.lines.length; },
      getLine: (index: number) => self.lines[index] === undefined ? undefined : { translateToString: () => self.lines[index] } } };
    xterms.instances.push(this);
  }
  open(host: HTMLElement) { this.element = document.createElement('div'); this.element.className = 'xterm'; this.element.tabIndex = -1; host.append(this.element); }
  loadAddon() {}
  onWriteParsed(callback: () => void) { this.writeParsedHandlers.add(callback); return { dispose: vi.fn(() => { this.writeParsedHandlers.delete(callback); }) }; }
  onData(callback: (value: string) => void) { this.data = callback; return { dispose: vi.fn() }; }
  attachCustomKeyEventHandler(handler: (event: any) => boolean) { this.keyHandler = handler; }
  hasSelection() { return this.selection.length > 0; }
  getSelection() { return this.selection; }
} }));
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class { fit = vi.fn(); dispose = vi.fn(); constructor() { xterms.fitAddons.push(this); } } }));
vi.mock('@xterm/addon-search', () => ({ SearchAddon: class { findNext = vi.fn(); findPrevious = vi.fn(); dispose = vi.fn(); constructor() { xterms.searchAddons.push(this); } } }));

export type TestSession = { sessionId: string; cwd: string; profile: string; title: string; running: boolean };
export type TestChunk = { sessionId: string; sequence: number; text: string; stream: string };
export const makeSession = (sessionId = 'session-1', extra: Partial<TestSession> = {}): TestSession =>
  ({ sessionId, cwd: 'C:\\dev', profile: 'powershell', title: 'PowerShell', running: true, ...extra });

export function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((done, fail) => { resolve = done; reject = fail; });
  return { promise, resolve, reject };
}

// Promise/tick drain only: no sleep, real backend, or native shell.
export async function settle() { for (let i = 0; i < 40; i += 1) { await Promise.resolve(); await tick(); } }
export async function advance(ms: number) { await vi.advanceTimersByTimeAsync(ms); await settle(); }

export const START_COMMANDS = ['start_persistent_terminal', 'start_stack_terminal'];

export function createTerminalHarness() {
  const handlers = new Map<string, Set<(event: { payload: any }) => void>>();
  const state = {
    sessions: [] as TestSession[],
    nextNumber: 1,
    ledger: [] as Array<{ command: string; args: any }>,
    start: (async () => { const s = makeSession(`session-${state.nextNumber++}`); state.sessions.push(s); return s; }) as () => Promise<TestSession>,
    startRequests: [] as any[],
    /** Latest attached output channel per session (what the backend would write frames to). */
    channels: new Map<string, { onmessage: (message: unknown) => void }>(),
    /** Next stream position the mocked backend has produced per session. */
    offsets: new Map<string, number>(),
    /** Everything the mocked backend produced per session (its replay ring), as [offset, bytes] pieces. */
    produced: new Map<string, Array<{ offset: number; bytes: Uint8Array }>>(),
    closed: new Set<string>(),
    attach: (async (_sessionId: string, _fromOffset: number) => undefined) as (sessionId: string, fromOffset: number) => Promise<unknown>,
    resize: (async () => undefined) as (args: any) => Promise<unknown>,
    stop: (async (_id: string) => undefined) as (id: string) => Promise<void>,
    write: (async (_args: any) => undefined) as (args: any) => Promise<unknown>,
    rename: null as null | ((id: string, title: string) => Promise<TestSession>),
    extra: {} as Record<string, (args: any) => unknown>,
    clipboardText: '',
    clipboardWrites: [] as string[]
  };

  function install() {
    handlers.clear();
    xterms.instances.length = 0; xterms.searchAddons.length = 0; xterms.fitAddons.length = 0;
    Object.assign(state, { sessions: [], nextNumber: 1, ledger: [], startRequests: [], clipboardText: '', clipboardWrites: [], rename: null, extra: {} });
    state.start = async () => { const s = makeSession(`session-${state.nextNumber++}`); state.sessions.push(s); return s; };
    state.channels.clear(); state.offsets.clear(); state.produced.clear(); state.closed.clear();
    state.attach = async () => undefined;
    state.resize = async () => undefined;
    state.stop = async () => undefined;
    state.write = async () => undefined;
    vi.stubGlobal('ResizeObserver', class { observe() {} disconnect() {} });
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(800);
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(480);
    vi.spyOn(console, 'error').mockImplementation(() => {});
    vi.spyOn(console, 'debug').mockImplementation(() => {});
    Object.defineProperty(navigator, 'clipboard', { configurable: true, value: {
      writeText: vi.fn(async (text: string) => { state.clipboardWrites.push(text); }),
      readText: vi.fn(async () => state.clipboardText)
    } });
    const tauri = tauriMocks();
    tauri.listen.mockImplementation(async (name: string, callback: (event: { payload: any }) => void) => {
      const set = handlers.get(name) ?? new Set();
      set.add(callback); handlers.set(name, set);
      return vi.fn(() => { set.delete(callback); });
    });
    tauri.emitTo.mockImplementation(async () => undefined);
    tauri.invoke.mockImplementation(async (command: string, args?: any) => {
      state.ledger.push({ command, args });
      switch (command) {
        case 'list_stack_terminals': return state.sessions.map((s) => ({ ...s }));
        case 'start_persistent_terminal': return state.start();
        case 'start_stack_terminal': state.startRequests.push(args); return state.start();
        case 'attach_stack_terminal_session': {
          state.channels.set(args.sessionId, args.channel);
          replayFrom(args.sessionId, Number(args.fromOffset));
          return state.attach(args.sessionId, Number(args.fromOffset));
        }
        case 'ack_stack_terminal_output': return undefined;
        case 'detach_stack_terminal_session': { state.channels.delete(args.sessionId); return undefined; }
        case 'resize_stack_terminal': return state.resize(args);
        case 'write_stack_terminal': return state.write(args);
        case 'stop_stack_terminal': {
          try { await state.stop(args.sessionId); } finally { state.sessions = state.sessions.filter((s) => s.sessionId !== args.sessionId); }
          return;
        }
        case 'rename_stack_terminal': {
          const renamed = state.rename ? await state.rename(args.sessionId, args.title) : { ...state.sessions.find((s) => s.sessionId === args.sessionId)!, title: args.title };
          state.sessions = state.sessions.map((s) => s.sessionId === renamed.sessionId ? renamed : s);
          return renamed;
        }
        default:
          if (state.extra[command]) return state.extra[command](args);
          if (['reveal_stack_item', 'open_stack_item', 'open_stack_terminal_here', 'open_stack_folder_in_vscode'].includes(command)) return undefined;
          throw new Error(`Unexpected terminal test IPC: ${command}`);
      }
    });
  }

  const calls = (...names: string[]) => state.ledger.filter((c) => names.includes(c.command));
  const writes = () => calls('write_stack_terminal').map((c) => c.args);
  const starts = () => calls(...START_COMMANDS);
  const listenerCount = (name: string) => handlers.get(name)?.size ?? 0;
  const totalListeners = () => [...handlers.values()].reduce((n, set) => n + set.size, 0);

  async function emit(name: string, payload: unknown = {}) {
    const set = handlers.get(name);
    expect(set && set.size, `no listener registered for ${name}`).toBeTruthy();
    for (const handler of [...set!]) handler({ payload });
    await settle();
  }
  const frameBytes = (value: string | Uint8Array) => (typeof value === 'string' ? new TextEncoder().encode(value) : value);
  const send = (sessionId: string, frame: Parameters<typeof encodeTerminalFrame>[0]) => {
    const bytes = encodeTerminalFrame(frame);
    // Tauri hands a raw body to JS as an ArrayBuffer.
    state.channels.get(sessionId)?.onmessage(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength));
  };
  const record = (sessionId: string, offset: number, bytes: Uint8Array) => {
    const pieces = state.produced.get(sessionId) ?? [];
    pieces.push({ offset, bytes });
    state.produced.set(sessionId, pieces);
  };
  /** What the backend does on attach: replay its ring from the position the renderer already holds. */
  const replayFrom = (sessionId: string, fromOffset: number) => {
    for (const piece of state.produced.get(sessionId) ?? []) {
      const end = piece.offset + piece.bytes.length;
      if (end <= fromOffset) continue;
      const skip = Math.max(0, fromOffset - piece.offset);
      send(sessionId, { kind: 'output', offset: piece.offset + skip, bytes: piece.bytes.subarray(skip) });
    }
    if (state.closed.has(sessionId)) send(sessionId, { kind: 'closed', reason: 'exited' });
  };
  /** Output at the backend's next stream position (the `sequence`/`stream` arguments are legacy and ignored). */
  async function deliverOutput(sessionId: string, value: string | Uint8Array, _sequence?: number, _stream = 'stdout') {
    const bytes = frameBytes(value);
    const offset = state.offsets.get(sessionId) ?? 0;
    state.offsets.set(sessionId, offset + bytes.length);
    record(sessionId, offset, bytes);
    send(sessionId, { kind: 'output', offset, bytes });
    await settle();
  }
  /** Output at an explicit stream position: duplicates, replays and holes. */
  async function deliverOutputAt(sessionId: string, value: string | Uint8Array, offset: number) {
    const bytes = frameBytes(value);
    state.offsets.set(sessionId, Math.max(state.offsets.get(sessionId) ?? 0, offset + bytes.length));
    record(sessionId, offset, bytes);
    send(sessionId, { kind: 'output', offset, bytes });
    await settle();
  }
  async function deliverGap(sessionId: string, lost: number) {
    const offset = state.offsets.get(sessionId) ?? 0;
    state.offsets.set(sessionId, offset + lost);
    send(sessionId, { kind: 'gap', offset, lost });
    await settle();
  }
  async function deliverCwd(sessionId: string, cwd: string) {
    send(sessionId, { kind: 'cwd', cwd });
    await settle();
  }
  /** The shell ended: the in-band CLOSED frame after the final output, then the targeted closed event. */
  async function deliverExit(sessionId: string) {
    const session = state.sessions.find((s) => s.sessionId === sessionId);
    if (session) session.running = false;
    state.closed.add(sessionId);
    send(sessionId, { kind: 'closed', reason: 'exited' });
    await emit('stack-terminal:closed', { sessionId });
  }
  // ---------------------------------------------------------------------------------------------------

  async function openPanel(Component: any): Promise<RenderResult<any>> {
    const view = render(Component);
    await settle();
    await emit('terminal-panel:open');
    return view;
  }
  const terminalFor = (log: HTMLElement) => {
    const element = log.querySelector('.xterm');
    const term = xterms.instances.find((t) => t.element === element);
    expect(term, 'log must own a live xterm double').toBeDefined();
    return term;
  };
  const codeForKey = (key: string) => {
    if (/^[a-zA-Z]$/.test(key)) return `Key${key.toUpperCase()}`;
    if (/^[0-9]$/.test(key)) return `Digit${key}`;
    return ({ '=': 'Equal', '+': 'Equal', '-': 'Minus', '_': 'Minus', ' ': 'Space' } as Record<string, string>)[key] ?? key;
  };
  const press = (term: any, init: Partial<{ key: string; code: string; ctrlKey: boolean; shiftKey: boolean; altKey: boolean; metaKey: boolean; type: string }>) => {
    const event = { type: 'keydown', key: '', code: codeForKey(init.key ?? ''), ctrlKey: false, shiftKey: false, altKey: false, metaKey: false,
      preventDefault: vi.fn(), stopPropagation: vi.fn(), ...init };
    const result = term.keyHandler(event);
    return { result, event };
  };
  const attachCalls = (sessionId?: string) => calls('attach_stack_terminal_session').filter((call) => !sessionId || call.args.sessionId === sessionId);
  return { state, install, calls, attachCalls, writes, starts, listenerCount, totalListeners, emit, deliverOutput, deliverOutputAt, deliverGap, deliverCwd, deliverExit, openPanel, terminalFor, press };
}

/**
 * Collects unhandled promise rejections raised during a test and removes them from vitest's failure list.
 * Used to pin down production code that (today) lets a rejected IPC escape as an unhandled rejection.
 */
const realSetImmediate = globalThis.setImmediate;
export function captureUnhandledRejections() {
  const previous = process.listeners('unhandledRejection');
  process.removeAllListeners('unhandledRejection');
  const errors: unknown[] = [];
  const own = (reason: unknown) => { errors.push(reason); };
  process.on('unhandledRejection', own);
  return { errors, async restore() {
    await new Promise<void>((r) => realSetImmediate(r)); await new Promise<void>((r) => realSetImmediate(r));
     process.removeListener('unhandledRejection', own); for (const l of previous) process.on('unhandledRejection', l as any); } };
}

export type TerminalHarness = ReturnType<typeof createTerminalHarness>;
