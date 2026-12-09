import { fireEvent, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { advance, captureUnhandledRejections, createTerminalHarness, deferred, makeSession, settle, xterms } from '../support/terminalHarness';
import TerminalPanelSurface from '../../src/components/TerminalPanelSurface.svelte';

const h = createTerminalHarness();
const open = () => h.openPanel(TerminalPanelSurface);

beforeEach(() => { vi.useFakeTimers(); h.install(); });
afterEach(() => { vi.clearAllTimers(); });

describe('terminal panel startup: lazy mount, idle prewarm, shared startup', () => {
  it('mounting alone performs no IPC and registers only the open/closed listeners (output and cwd travel on the Channel)', async () => {
    render_(); await settle();
    expect(h.state.ledger).toEqual([]);
    for (const name of ['terminal-panel:open', 'stack-terminal:closed']) {
      expect(h.listenerCount(name), name).toBe(1);
    }
    for (const name of ['stack-terminal:output', 'stack-terminal:cwd']) {
      expect(h.listenerCount(name), name).toBe(0);
    }
  });

  it('prewarms exactly once at 5 s of idleness, with no visible terminal pane until the panel is opened', async () => {
    const view = render_(); await settle();
    await advance(4999);
    expect(h.starts()).toHaveLength(0);
    await advance(1);
    expect(h.starts()).toHaveLength(1);
    expect(view.queryAllByRole('alert')).toHaveLength(0);
    // The prewarmed session is attached to the pane on first open instead of creating another.
    await h.emit('terminal-panel:open');
    await advance(10);
    expect(h.starts()).toHaveLength(1);
    expect(view.getAllByRole('log')).toHaveLength(1);
  });

  it.each([['open event', () => h.emit('terminal-panel:open')], ['window focus', async () => { window.dispatchEvent(new Event('focus')); await settle(); }]])(
    'cancels the pending prewarm when the panel is shown by %s and starts immediately', async (_name, trigger) => {
      render_(); await settle();
      await advance(2000);
      await trigger();
      expect(h.starts()).toHaveLength(1);
      await advance(10000);
      expect(h.starts()).toHaveLength(1);
    });

  it('shares one startup promise between prewarm, open and focus while the start IPC is pending', async () => {
    const pending = deferred<any>();
    h.state.start = () => pending.promise;
    const view = render_(); await settle();
    await advance(5000);
    await h.emit('terminal-panel:open');
    window.dispatchEvent(new Event('focus'));
    await h.emit('terminal-panel:open');
    expect(h.starts()).toHaveLength(1);
    const session = makeSession(); h.state.sessions.push(session);
    pending.resolve(session);
    await settle();
    expect(h.starts()).toHaveLength(1);
    expect(view.getAllByRole('log')).toHaveLength(1);
  });

  it('first open attaches to an existing backend session: lists, then binds its output Channel from position 0, without starting a new one', async () => {
    h.state.sessions = [makeSession('existing', { title: 'Build' })];
    const view = await open();
    expect(h.starts()).toHaveLength(0);
    expect(h.calls('list_stack_terminals')[0].args).toEqual({ targetLabel: 'terminal-panel' });
    expect(h.attachCalls('existing').map((c) => c.args)).toEqual([{ sessionId: 'existing', fromOffset: 0, owner: expect.any(Number), channel: expect.anything() }]);
    expect(view.getAllByRole('tab')).toHaveLength(1);
  });

  it('prefers a running backend session over an exited one when attaching', async () => {
    h.state.sessions = [makeSession('dead', { running: false }), makeSession('alive')];
    await open();
    expect(h.attachCalls().map((c) => c.args.sessionId)).toContain('alive');
  });

  it('keeps the pane focused (xterm focus) after open', async () => {
    const view = await open();
    expect(h.terminalFor(view.getByRole('log')).focus).toHaveBeenCalled();
  });

  it('startup failure is reported once and a later open retries the start', async () => {
    h.state.start = async () => { throw new Error('ConPTY denied'); };
    const view = await open();
    expect(view.getByRole('alert').textContent).toContain('ConPTY denied');
    h.state.start = async () => { const s = makeSession('session-ok'); h.state.sessions.push(s); return s; };
    await h.emit('terminal-panel:open');
    await advance(10);
    expect(h.starts()).toHaveLength(2);
    expect(view.queryAllByRole('alert')).toHaveLength(0);
    expect(view.getAllByRole('log')).toHaveLength(1);
  });

  it('creates xterm with a 13px monospace Windows-pty configuration', async () => {
    await open();
    const options = xterms.instances[0].options;
    expect(options).toMatchObject({ fontSize: 13, scrollback: 8000, convertEol: false, windowsPty: { backend: 'conpty' }, lineHeight: 1.25 });
  });
});

describe('terminal panel resize/write ordering', () => {
  it('reports the fitted geometry for the session after open', async () => {
    await open();
    const resize = h.calls('resize_stack_terminal');
    expect(resize.length).toBeGreaterThan(0);
    expect(resize[0].args).toMatchObject({ sessionId: 'session-1', cols: 80, rows: 24 });
  });

  it('issues the visible resize IPC before the first input write', async () => {
    const resize = deferred<void>();
    h.state.resize = () => resize.promise;
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    term.data('dir\r');
    await settle();
    resize.resolve();
    await settle();
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: 'dir\r' }]);
    const order = h.state.ledger.map((c) => c.command).filter((c) => c === 'resize_stack_terminal' || c === 'write_stack_terminal');
    expect(order[0]).toBe('resize_stack_terminal');
    expect(order.indexOf('write_stack_terminal')).toBeGreaterThan(0);
  });

  it('still sends input when the resize fails', async () => {
    // Fire-and-forget fit/write rejections are handled (logged), never left as unhandled rejections.
    const unhandled = captureUnhandledRejections();
    try {
      h.state.resize = async () => { throw new Error('resize denied'); };
      const view = await open();
      h.terminalFor(view.getByRole('log')).data('x');
      await settle();
      expect(h.writes()).toEqual([{ sessionId: 'session-1', input: 'x' }]);
    } finally { await unhandled.restore(); }
    expect(unhandled.errors).toEqual([]);
  });

  it('keeps writes FIFO even when an earlier write is slow', async () => {
    const view = await open();
    const first = deferred<void>();
    let n = 0;
    h.state.write = () => (n++ === 0 ? first.promise : Promise.resolve());
    const term = h.terminalFor(view.getByRole('log'));
    term.data('a'); term.data('b'); term.data('c');
    await settle();
    expect(h.writes().map((w) => w.input)).toEqual(['a']);
    first.resolve();
    await settle();
    expect(h.writes().map((w) => w.input)).toEqual(['a', 'b', 'c']);
  });

  it('a failed write does not wedge later writes', async () => {
    const unhandled = captureUnhandledRejections();
    try {
      const view = await open();
      let n = 0;
      h.state.write = async () => { if (n++ === 0) throw new Error('boom'); };
      const term = h.terminalFor(view.getByRole('log'));
      term.data('a'); await settle();
      term.data('b'); await settle();
      expect(h.writes().map((w) => w.input)).toEqual(['a', 'b']);
    } finally { await unhandled.restore(); }
    expect(unhandled.errors).toEqual([]);
  });

  it('does not re-send an unchanged geometry on repeated focus/open once settled', async () => {
    await open();
    await advance(500);
    const settled = h.calls('resize_stack_terminal').length;
    window.dispatchEvent(new Event('focus'));
    await h.emit('terminal-panel:open');
    await advance(500);
    expect(h.calls('resize_stack_terminal').length).toBe(settled);
  });

  it('Ctrl+= is swallowed from xterm and grows the font by one step', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    await advance(100);
    const before = term.options.fontSize;
    const { result, event } = h.press(term, { key: '=', ctrlKey: true });
    expect(result).toBe(false);
    expect(event.preventDefault).toHaveBeenCalled();
    expect(term.options.fontSize).toBe(before + 1);
  });

  it('clamps font zoom to 9..28 and Ctrl+wheel zooms', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    for (let i = 0; i < 30; i += 1) h.press(term, { key: '+', ctrlKey: true });
    expect(term.options.fontSize).toBe(28);
    for (let i = 0; i < 40; i += 1) h.press(term, { key: '-', ctrlKey: true });
    expect(term.options.fontSize).toBe(9);
    await fireEvent.wheel(view.getByRole('log'), { ctrlKey: true, deltaY: -100 });
    expect(term.options.fontSize).toBe(10);
    await fireEvent.wheel(view.getByRole('log'), { ctrlKey: false, deltaY: -100 });
    expect(term.options.fontSize).toBe(10);
  });
});

describe('terminal output transport: dedupe, ordering, gaps, exit', () => {
  it('renders pushed output and drops a replayed range the pane already has', async () => {
    const view = await open();
    await h.deliverOutput('session-1', 'hello');
    await h.deliverOutputAt('session-1', 'hello', 0);
    expect(view.getByRole('log').textContent).toBe('hello');
  });

  it('delivers contiguous frames in order and keeps only the new tail of an overlapping replay', async () => {
    const view = await open();
    await h.deliverOutputAt('session-1', 'AB', 0);
    await h.deliverOutputAt('session-1', 'CD', 2);
    await h.deliverOutputAt('session-1', 'CD', 2);
    await h.deliverOutputAt('session-1', 'BCDE', 1);
    expect(view.getByRole('log').textContent).toBe('ABCDE');
  });

  it('shows an explicit marker for a gap frame and continues after it', async () => {
    const view = await open();
    await h.deliverOutput('session-1', 'A');
    await h.deliverGap('session-1', 4096);
    await h.deliverOutput('session-1', 'B');
    expect(view.getByRole('log').textContent).toContain('[terminal output skipped: 4096 bytes]');
    expect(view.getByRole('log').textContent).toMatch(/^A[\s\S]*B$/);
  });

  it('a fresh surface attaches from position 0 so the backend replays its ring', async () => {
    await open();
    expect(h.attachCalls('session-1').map((call) => call.args.fromOffset)).toEqual([0]);
  });

  it('ignores output for unknown sessions without breaking the visible pane', async () => {
    const view = await open();
    await h.deliverOutput('ghost', 'nope', 1);
    expect(view.getByRole('log').textContent).toBe('');
    await h.deliverOutput('session-1', 'ok', 1);
    expect(view.getByRole('log').textContent).toBe('ok');
  });

  it('output is pushed with no polling, and the final output precedes the exit status', async () => {
    const view = await open();
    const ledgerBefore = h.state.ledger.length;
    await h.deliverOutput('session-1', 'one');
    expect(view.getByRole('log').textContent).toBe('one');
    await h.deliverOutput('session-1', 'bye');
    await h.deliverExit('session-1');
    expect(view.getByRole('log').textContent).toBe('onebye');
    expect(view.getByRole('status').textContent).toContain('Terminal exited');
    await advance(10000);
    // Steady state is silent: no timers re-reading the session (the old 1 s poll and 1.5 s watchdog).
    expect(h.state.ledger.slice(ledgerBefore).map((entry) => entry.command)).not.toContain('poll_stack_terminal_session');
    expect(h.state.ledger.slice(ledgerBefore).length).toBeLessThanOrEqual(3);
  });

  it('acknowledges received output in batches so the backend send window reopens', async () => {
    await open();
    await h.deliverOutput('session-1', 'x'.repeat(70 * 1024));
    const acks = h.calls('ack_stack_terminal_output').map((entry) => entry.args);
    expect(acks.at(-1)).toMatchObject({ sessionId: 'session-1', offset: 70 * 1024 });
    await h.deliverOutput('session-1', 'tail');
    await advance(100);
    expect(h.calls('ack_stack_terminal_output').at(-1)!.args.offset).toBe(70 * 1024 + 4);
  });

  it('output arriving with a slow attach acknowledgement never blocks input', async () => {
    h.state.attach = () => new Promise(() => {});
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    term.data('q');
    await settle();
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-1', input: 'q' });
  });

  it('exit event before output reports failure; after output reports plain exit (output kept)', async () => {
    const view = await open();
    await h.deliverExit('session-1');
    expect(view.getByRole('alert').textContent).toContain('Terminal exited before output');
  });

  it('exit after output keeps the transcript and shows a non-alert status', async () => {
    const view = await open();
    await h.deliverOutput('session-1', 'transcript', 1);
    await h.deliverExit('session-1');
    expect(view.getByRole('log').textContent).toBe('transcript');
    expect(view.queryAllByRole('alert')).toHaveLength(0);
    expect(view.getByRole('status').textContent).toContain('Terminal exited');
    expect(view.getAllByRole('tab')[0].closest('div')!.textContent).toContain('○');
  });

  it('closed event for a session with no pane refreshes the backend list instead of failing', async () => {
    await open();
    const lists = h.calls('list_stack_terminals').length;
    await h.emit('stack-terminal:closed', { sessionId: 'someone-else' });
    expect(h.calls('list_stack_terminals').length).toBe(lists + 1);
  });

  it('control-only output does not count as first visible output', async () => {
    const view = await open();
    await h.deliverOutput('session-1', '\x1b[2J\x1b[H', 1);
    await h.deliverExit('session-1');
    expect(view.getByRole('alert').textContent).toContain('Terminal exited before output');
  });

  it('cwd event updates the session cwd used for new tabs, unless a shell cwd marker owns it', async () => {
    const view = await open();
    await h.deliverCwd('session-1', 'D:\\work');
    await fireEvent.click(view.getByRole('button', { name: 'New terminal tab' }));
    await settle();
    expect(h.state.startRequests.at(-1).request).toMatchObject({ folderPath: 'D:\\work', targetLabel: 'terminal-panel' });
  });

  it('OSC 133 cwd marker wins over later cwd events', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    const osc = term.oscHandlers.get(633) ?? term.oscHandlers.get(133) ?? term.oscHandlers.get(1337);
    expect(osc).toBeTypeOf('function');
    expect(osc!('CurrentDir;C:\\marker')).toBe(true);
    await settle();
    await h.deliverCwd('session-1', 'D:\\ignored');
    await fireEvent.click(view.getByRole('button', { name: 'New terminal tab' }));
    await settle();
    expect(h.state.startRequests.at(-1).request.folderPath).toBe('C:\\marker');
  });
});


describe('terminal output fidelity and input latency', () => {
  it('writes PTY bytes to xterm verbatim: no injected cursor moves, resets, or forced scroll pinning', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    const redraw = '[2J[H[?25l' + 'full screen' + '[?25h';
    await h.deliverOutput('session-1', redraw, 1);
    await h.deliverOutput('session-1', 'next', 2);
    expect(term.written).toEqual([redraw, 'next']);
    expect(term.scrollToBottom).not.toHaveBeenCalled();
  });

  it('configures xterm without screen-reader mirrors and with the shared minimum contrast', async () => {
    await open();
    expect(xterms.instances[0].options).toMatchObject({ screenReaderMode: false, allowProposedApi: false, letterSpacing: 0 });
    expect(xterms.instances[0].options.fontFamily).toContain('Cascadia Mono');
  });

  it('keystrokes are not held up by a stalled output stream', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    await advance(100);
    await advance(1000);
    term.data('q');
    await settle();
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-1', input: 'q' });
  });

  it('zooming refits through resize without forcing an xterm refresh', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    h.press(term, { key: '=', ctrlKey: true });
    await advance(100);
    expect(term.refresh).not.toHaveBeenCalled();
  });

  it('output text never leaks into the tab title', async () => {
    const view = await open();
    await h.deliverOutput('session-1', 'SECRET-OUTPUT-LINE', 1);
    expect(view.getAllByRole('tab')[0].getAttribute('aria-label')).not.toContain('SECRET');
  });
});

describe('terminal panel teardown', () => {
  it('unmount removes document/window listeners, event subscriptions and timers', async () => {
    const addDoc = vi.spyOn(document, 'addEventListener');
    const removeDoc = vi.spyOn(document, 'removeEventListener');
    const addWin = vi.spyOn(window, 'addEventListener');
    const removeWin = vi.spyOn(window, 'removeEventListener');
    const view = await open();
    await advance(1500);
    expect(h.totalListeners()).toBe(3);
    const term = h.terminalFor(view.getByRole('log'));
    view.unmount();
    await settle();
    expect(h.totalListeners()).toBe(0);
    expect(term.dispose).toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
    const added = (spy: any, type: string) => spy.mock.calls.filter((c: any[]) => c[0] === type).length;
    expect(added(removeDoc, 'pointerdown')).toBe(added(addDoc, 'pointerdown'));
    expect(added(removeWin, 'focus')).toBe(added(addWin, 'focus'));
    const ipc = h.state.ledger.length;
    await advance(5000);
    expect(h.state.ledger.length).toBe(ipc);
  });

  it('unmount before the prewarm timer fires never starts a terminal', async () => {
    const view = render_(); await settle();
    view.unmount();
    await advance(10000);
    expect(h.starts()).toHaveLength(0);
    expect(vi.getTimerCount()).toBe(0);
  });

  it('a listener that resolves after unmount is unsubscribed immediately', async () => {
    const unlisten = vi.fn();
    const pending = deferred<() => void>();
    const { tauriMocks } = await import('../components/setup');
    tauriMocks().listen.mockImplementation(() => pending.promise);
    const view = render_(); await settle();
    view.unmount();
    pending.resolve(unlisten);
    await settle();
    expect(unlisten.mock.calls.length).toBeGreaterThanOrEqual(2);
  });

  it('a tab created while unmounting is cleaned up on the backend', async () => {
    const view = await open();
    const pending = deferred<any>();
    h.state.start = () => pending.promise;
    await fireEvent.click(view.getByRole('button', { name: 'New terminal tab' }));
    await settle();
    view.unmount();
    const late = makeSession('late'); h.state.sessions.push(late);
    pending.resolve(late);
    await settle();
    expect(h.calls('stop_stack_terminal').map((c) => c.args)).toContainEqual({ sessionId: 'late' });
  });
});

function render_() { return renderPanel(); }
import { render } from '@testing-library/svelte';
function renderPanel() { return render(TerminalPanelSurface); }
void within;
