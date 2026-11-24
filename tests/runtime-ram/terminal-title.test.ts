import type { RenderResult } from '@testing-library/svelte';
import { cleanup, fireEvent, render } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import TerminalPanelSurface from '../../src/components/TerminalPanelSurface.svelte';
import { buildTerminalTabTitle } from '../../src/features/terminal/terminalTabTitle';
import { tauriMocks } from '../components/setup';
import { encodeTerminalFrame } from '../../src/features/terminal/terminalFrames';

const terminals = vi.hoisted(() => [] as any[]);
vi.mock('@xterm/xterm', () => ({ Terminal: class {
  element: HTMLElement | null = null; cols = 80; rows = 24;
  buffer = { active: { baseY: 0, cursorY: 0, cursorX: 0 } };
  parser = { registerOscHandler: () => ({ dispose() {} }) };
  unicode = { activeVersion: '' }; options: Record<string, unknown>;
  write = vi.fn((input: string | Uint8Array, done?: () => void) => { if (this.element) this.element.textContent += typeof input === 'string' ? input : new TextDecoder().decode(input); done?.(); });
  constructor(options: Record<string, unknown>) { this.options = options; terminals.push(this); }
  open(host: HTMLElement) { this.element = document.createElement('div'); this.element.className = 'xterm'; host.append(this.element); }
  loadAddon() {} registerLinkProvider() {} onData() { return { dispose() {} }; } attachCustomKeyEventHandler() {}
  focus() {} scrollToBottom() {} hasSelection() { return false; } getSelection() { return ''; }
  reset() { if (this.element) this.element.textContent = ''; } dispose() { this.element?.remove(); }
} }));
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class { fit() {} dispose() {} } }));
vi.mock('@xterm/addon-search', () => ({ SearchAddon: class { dispose() {} } }));
vi.mock('@xterm/addon-serialize', () => ({ SerializeAddon: class { serialize() { return ''; } dispose() {} } }));
vi.mock('@xterm/addon-unicode11', () => ({ Unicode11Addon: class {} }));
vi.mock('@xterm/addon-web-links', () => ({ WebLinksAddon: class {} }));
vi.mock('@xterm/addon-webgl', () => ({ WebglAddon: class { onContextLoss() {} dispose() {} } }));
const listeners = new Map<string, (event: { payload: any }) => void>();
let sessions: any[] = [];
let startGate: Promise<void> | null = null;
const probe = (view: RenderResult<any>) => (view.component as any).__ramProbe();
async function settle() { for (let i = 0; i < 40; i++) { await Promise.resolve(); await tick(); } }
async function emit(name: string, payload: any = {}) { expect(listeners.has(name)).toBe(true); listeners.get(name)!({ payload }); await settle(); }
const channels = new Map<string, { onmessage: (message: unknown) => void }>();
const offsets = new Map<string, number>();
// The mocked backend's replay ring: replayed from the renderer's position when its channel (re)attaches.
const produced = new Map<string, Array<{ offset: number; bytes: Uint8Array }>>();
function deliver(sessionId: string, offset: number, bytes: Uint8Array) {
  const frame = encodeTerminalFrame({ kind: 'output', offset, bytes });
  channels.get(sessionId)?.onmessage(frame.buffer.slice(frame.byteOffset, frame.byteOffset + frame.byteLength));
}
async function push(sessionId: string, text: string, at?: number) {
  const bytes = new TextEncoder().encode(text);
  const offset = at ?? offsets.get(sessionId) ?? 0;
  offsets.set(sessionId, Math.max(offsets.get(sessionId) ?? 0, offset + bytes.length));
  produced.set(sessionId, [...(produced.get(sessionId) ?? []), { offset, bytes }]);
  deliver(sessionId, offset, bytes);
  await settle();
}
beforeEach(() => {
  vi.useFakeTimers(); terminals.length = 0; listeners.clear(); sessions = []; startGate = null; channels.clear(); offsets.clear(); produced.clear();
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(800);
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(480);
  tauriMocks().listen.mockImplementation(async (name, callback) => { listeners.set(name, callback); return () => listeners.delete(name); });
  tauriMocks().invoke.mockImplementation(async (command: string, args?: any) => {
    if (command === 'list_stack_terminals') return [...sessions];
    if (command === 'start_persistent_terminal' || command === 'start_stack_terminal') {
      if (startGate) await startGate;
      const session = { sessionId: `session-${sessions.length + 1}`, cwd: 'C:\\dev', profile: 'powershell', title: 'PowerShell', running: true };
      sessions.push(session); return session;
    }
    if (command === 'attach_stack_terminal_session') {
      channels.set(args.sessionId, args.channel);
      for (const piece of produced.get(args.sessionId) ?? []) {
        const skip = Math.max(0, Number(args.fromOffset) - piece.offset);
        if (skip < piece.bytes.length) deliver(args.sessionId, piece.offset + skip, piece.bytes.subarray(skip));
      }
      return;
    }
    if (command === 'ack_stack_terminal_output' || command === 'detach_stack_terminal_session') return;
    if (['resize_stack_terminal', 'write_stack_terminal'].includes(command)) return;
    if (command === 'stop_stack_terminal') { sessions = sessions.filter((row) => row.sessionId !== args.sessionId); return; }
    throw new Error(`Unexpected title RAM IPC: ${command}`);
  });
});
afterEach(() => { cleanup(); vi.clearAllTimers(); });

it('title helper output is invariant across large/ANSI/empty/misleading output for all title inputs', () => {
  const inputs = [{}, { profileTitle: 'PowerShell' }, { cwd: 'C:\\dev\\repo' }, { manualTitle: 'My console', cwd: 'C:\\dev' },
    { cwd: 'C:\\dev\\repo', currentInputText: 'npm test' }, { cwd: 'C:\\dev\\repo', currentInputText: 'codex' }];
  for (const input of inputs) for (const recentOutputText of ['', 'error: rename title', '\x1b[31mRED\x1b[0m', 'X'.repeat(200000)]) {
    expect(buildTerminalTabTitle({ ...input, recentOutputText })).toBe(buildTerminalTabTitle(input));
  }
});

it('output retains replay with zero unused title-output metadata; re-delivered ranges and hidden-tab churn remain exact', async () => {
  const view = render(TerminalPanelSurface); await settle();
  await emit('terminal-panel:open');
  await vi.advanceTimersByTimeAsync(50); await settle();
  const text = 'R'.repeat(24000);
  await push('session-1', text);
  const afterOutput = probe(view);
  console.info('ram-terminal-title-output', JSON.stringify(afterOutput));
  expect.soft(afterOutput.titleOutputCharacters).toBe(0);
  expect(view.getByRole('log').textContent).toBe(text);
  // The backend replaying the same range after a re-attach adds nothing.
  await push('session-1', text, 0);
  expect(view.getByRole('log').textContent).toBe(text);
  const title = view.getAllByRole('tab')[0].textContent;
  await fireEvent.click(view.getByRole('button', { name: 'New terminal tab' })); await settle();
  await push('session-1', 'hidden tail');
  await fireEvent.click(view.getAllByRole('tab')[0]); await settle();
  expect(view.getByRole('log').textContent).toBe(text + 'hidden tail');
  expect(view.getAllByRole('tab')[0].textContent).toBe(title);
  console.info('ram-terminal-title-reattach', JSON.stringify(probe(view)));
  expect.soft(probe(view).titleOutputCharacters).toBe(0);
  view.unmount();
  expect(listeners.size).toBe(0);
});
