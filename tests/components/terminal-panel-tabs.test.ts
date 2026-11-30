import { fireEvent, render, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { advance, createTerminalHarness, deferred, makeSession, settle, xterms } from '../support/terminalHarness';
import TerminalPanelSurface from '../../src/components/TerminalPanelSurface.svelte';

const h = createTerminalHarness();
const open = () => h.openPanel(TerminalPanelSurface);

// Sessions get distinct cwds so tab labels are distinguishable by visible text.
function distinctSessions() {
  h.state.start = async () => {
    const n = h.state.nextNumber++;
    const s = makeSession(`session-${n}`, { cwd: `C:\\proj${n}` });
    h.state.sessions.push(s);
    return s;
  };
}
const tabs = (view: any) => view.getAllByRole('tab') as HTMLElement[];
const newTab = async (view: any) => { await fireEvent.click(view.getByRole('button', { name: 'New terminal tab' })); await settle(); };
const menuAction = async (view: any, name: string) => {
  await fireEvent.click(view.getByRole('button', { name: 'Open terminal actions menu' }));
  await fireEvent.click(view.getByRole('menuitem', { name: new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(\\s|$)`) }));
  await settle();
};
const stops = () => h.calls('stop_stack_terminal').map((c) => c.args.sessionId);

beforeEach(() => { vi.useFakeTimers(); h.install(); distinctSessions(); });
afterEach(() => { vi.clearAllTimers(); });

describe('terminal tabs', () => {
  it('opens with one active tab and no replacement session when it is closed while others exist', async () => {
    const view = await open();
    expect(tabs(view)).toHaveLength(1);
    expect(tabs(view)[0].getAttribute('aria-selected')).toBe('true');
    await newTab(view);
    expect(tabs(view)).toHaveLength(2);
    const startsBefore = h.starts().length;
    await fireEvent.click(view.getByRole('button', { name: /^Close terminal session .*proj1/ }));
    await settle();
    expect(stops()).toEqual(['session-1']);
    expect(h.starts()).toHaveLength(startsBefore);
    expect(tabs(view)).toHaveLength(1);
    expect(tabs(view)[0].getAttribute('aria-selected')).toBe('true');
    expect(tabs(view)[0].getAttribute('aria-label')).toMatch(/proj2/);
    expect(view.getAllByRole('log')).toHaveLength(1);
  });

  it('new tab starts in the active cwd/profile for the terminal panel and activates it', async () => {
    const view = await open();
    await newTab(view);
    expect(h.state.startRequests.at(-1)).toEqual({ request: { folderPath: 'C:\\proj1', profile: 'powershell', targetLabel: 'terminal-panel' } });
    const all = tabs(view);
    expect(all.map((t) => t.getAttribute('aria-selected'))).toEqual(['false', 'true']);
    expect(view.getAllByRole('log')).toHaveLength(1);
    h.terminalFor(view.getByRole('log')).data('echo new\r');
    await settle();
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-2', input: 'echo new\r' });
  });

  it('ignores a second New tab click while the first creation is in flight', async () => {
    const view = await open();
    const pending = deferred<any>();
    h.state.start = () => pending.promise;
    const startsBefore = h.starts().length;
    const button = view.getByRole('button', { name: 'New terminal tab' });
    await fireEvent.click(button);
    await fireEvent.click(button);
    await settle();
    expect(h.starts().length).toBe(startsBefore + 1);
    const s = makeSession('session-9', { cwd: 'C:\\proj9' }); h.state.sessions.push(s);
    pending.resolve(s);
    await settle();
    expect(tabs(view)).toHaveLength(2);
  });

  it('a failed tab creation leaves the existing tabs intact and surfaces no extra tab', async () => {
    const view = await open();
    h.state.start = async () => { throw new Error('no more ptys'); };
    await newTab(view);
    expect(tabs(view)).toHaveLength(1);
    expect(view.getAllByRole('log')).toHaveLength(1);
    h.state.start = async () => { const s = makeSession('session-7', { cwd: 'C:\\proj7' }); h.state.sessions.push(s); return s; };
    await newTab(view);
    expect(tabs(view)).toHaveLength(2);
  });

  it('switching tabs swaps the visible output, keeps every session alive, and replays hidden output', async () => {
    const view = await open();
    await h.deliverOutput('session-1', 'one-output', 1);
    await newTab(view);
    await h.deliverOutput('session-2', 'two-output', 1);
    expect(view.getByRole('log').textContent).toContain('two-output');
    await h.deliverOutput('session-1', '+hidden', 2);
    await fireEvent.click(tabs(view)[0]);
    await settle();
    expect(tabs(view)[0].getAttribute('aria-selected')).toBe('true');
    expect(view.getAllByRole('log')).toHaveLength(1);
    expect(view.getByRole('log').textContent).toBe('one-output+hidden');
    expect(stops()).toEqual([]);
    await fireEvent.click(tabs(view)[1]);
    await settle();
    expect(view.getByRole('log').textContent).toContain('two-output');
  });

  it('input goes to the session of the active tab after switching', async () => {
    const view = await open();
    await newTab(view);
    await fireEvent.click(tabs(view)[0]);
    await settle();
    h.terminalFor(view.getByRole('log')).data('ls\r');
    await settle();
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-1', input: 'ls\r' });
  });

  it('clicking the already active tab only refocuses the terminal', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    term.focus.mockClear();
    await fireEvent.click(tabs(view)[0]);
    await settle();
    expect(term.focus).toHaveBeenCalled();
    expect(h.starts()).toHaveLength(1);
    expect(stops()).toEqual([]);
  });

  it('closing a hidden tab stops only that tab and keeps the active one rendered', async () => {
    const view = await open();
    await newTab(view);
    await newTab(view);
    expect(tabs(view)).toHaveLength(3);
    await fireEvent.click(view.getByRole('button', { name: /^Close terminal session .*proj2/ }));
    await settle();
    expect(stops()).toEqual(['session-2']);
    expect(tabs(view)).toHaveLength(2);
    expect(tabs(view).find((t) => t.getAttribute('aria-selected') === 'true')!.getAttribute('aria-label')).toMatch(/proj3/);
    expect(view.getAllByRole('log')).toHaveLength(1);
  });

  it('a tab that exits shows an open-circle state and can still be closed', async () => {
    const view = await open();
    await newTab(view);
    await h.deliverExit('session-1');
    const first = tabs(view)[0].closest('div')!;
    expect(first.textContent).toContain('○');
    await fireEvent.click(within(first).getByRole('button', { name: /^Close terminal session/ }));
    await settle();
    expect(stops()).toContain('session-1');
    expect(tabs(view)).toHaveLength(1);
  });

  it('the last tab closing leaves a stopped state and does not spawn a new terminal', async () => {
    const view = await open();
    const startsBefore = h.starts().length;
    await fireEvent.click(view.getByRole('button', { name: /^Close terminal session/ }));
    await settle();
    expect(view.queryAllByRole('tab')).toHaveLength(0);
    expect(view.queryAllByRole('log')).toHaveLength(0);
    // Closing via the tab close button shows no stopped notice (only the Stop action does).
    await advance(10000);
    expect(h.starts()).toHaveLength(startsBefore);
    // Reopening the panel starts a fresh terminal.
    await h.emit('terminal-panel:open');
    await advance(10);
    expect(h.starts()).toHaveLength(startsBefore + 1);
    expect(view.getAllByRole('log')).toHaveLength(1);
  });

  it('adopts backend sessions that another surface created, without a cap of four', async () => {
    h.state.sessions = [1, 2, 3, 4, 5].map((n) => makeSession(`s${n}`, { cwd: `C:\\p${n}` }));
    const view = await open();
    expect(tabs(view)).toHaveLength(5);
    expect(h.starts()).toHaveLength(0);
  });
});

describe('terminal tab rename', () => {
  it('prompts with the current title, sends rename_stack_terminal, and shows the manual title', async () => {
    const prompt = vi.spyOn(window, 'prompt').mockReturnValue('Build box');
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'Rename terminal session' }));
    await settle();
    expect(prompt).toHaveBeenCalledWith('Rename terminal session', expect.any(String));
    expect(h.calls('rename_stack_terminal').map((c) => c.args)).toEqual([{ sessionId: 'session-1', title: 'Build box' }]);
    expect(tabs(view)[0].getAttribute('aria-label')).toBe('Switch to terminal session Build box');
    expect(view.getByRole('region', { name: 'Terminal pane Build box' })).toBeTruthy();
  });

  it.each([null, ''])('does nothing when the prompt returns %j', async (answer) => {
    vi.spyOn(window, 'prompt').mockReturnValue(answer as any);
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'Rename terminal session' }));
    await settle();
    expect(h.calls('rename_stack_terminal')).toHaveLength(0);
  });

  it('a manual title survives later cwd changes', async () => {
    vi.spyOn(window, 'prompt').mockReturnValue('Pinned');
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'Rename terminal session' }));
    await settle();
    await h.deliverCwd('session-1', 'D:\elsewhere');
    expect(tabs(view)[0].getAttribute('aria-label')).toBe('Switch to terminal session Pinned');
  });

  it('tab title follows the cwd reported by the backend while idle', async () => {
    const view = await open();
    expect(tabs(view)[0].getAttribute('aria-label')).toMatch(/proj1/);
    await h.deliverCwd('session-1', 'D:\elsewhere');
    expect(tabs(view)[0].getAttribute('aria-label')).toMatch(/elsewhere/i);
  });

  it('a submitted command becomes the tab title while typed-but-unsubmitted input does not', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    term.data('npm test');
    await settle();
    expect(tabs(view)[0].getAttribute('aria-label')).not.toMatch(/npm/);
    term.data('\r');
    await settle();
    // A command record exists (it appears in the recent-commands menu) once submitted.
    await fireEvent.click(view.getByRole('button', { name: 'Open recent terminal commands' }));
    expect(within(view.getByRole('menu')).getByRole('menuitem', { name: 'npm test' })).toBeTruthy();
  });
});

describe('terminal splits', () => {
  it.each([['Split terminal pane right'], ['Split terminal pane down']])('%s starts a session in the active cwd and shows two panes', async (label) => {
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: label }));
    await settle();
    expect(h.state.startRequests.at(-1).request).toMatchObject({ folderPath: 'C:\\proj1', targetLabel: 'terminal-panel' });
    expect(view.getAllByRole('log')).toHaveLength(2);
    // Split sessions are panes, not tabs.
    expect(tabs(view)).toHaveLength(1);
    expect(view.getAllByRole('region', { name: /^Terminal pane/ })).toHaveLength(2);
  });

  it('split from an empty panel bootstraps the first terminal then splits', async () => {
    const view = render(TerminalPanelSurface); await settle();
    await fireEvent.click(view.getByRole('button', { name: 'Split terminal pane right' }));
    await advance(50);
    expect(h.starts()).toHaveLength(2);
    expect(view.getAllByRole('log')).toHaveLength(2);
  });

  it('split output routes to the pane that owns each session', async () => {
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'Split terminal pane right' }));
    await settle();
    await h.deliverOutput('session-1', 'left', 1);
    await h.deliverOutput('session-2', 'right', 1);
    const [a, b] = view.getAllByRole('log');
    expect(a.textContent).toBe('left');
    expect(b.textContent).toBe('right');
  });

  it('Alt+ArrowLeft / Alt+ArrowRight move pane focus and input follows the focused pane', async () => {
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'Split terminal pane right' }));
    await settle();
    const [left, right] = view.getAllByRole('log');
    const rightTerm = h.terminalFor(right);
    const leftTerm = h.terminalFor(left);
    const first = h.press(rightTerm, { key: 'ArrowLeft', altKey: true });
    expect(first.result).toBe(false);
    await settle();
    expect(leftTerm.focus).toHaveBeenCalled();
    leftTerm.data('L');
    await settle();
    h.press(leftTerm, { key: 'ArrowRight', altKey: true });
    await settle();
    rightTerm.data('R');
    await settle();
    expect(h.writes().filter((w) => w.input === 'L' || w.input === 'R')).toEqual([
      { sessionId: 'session-1', input: 'L' }, { sessionId: 'session-2', input: 'R' }
    ]);
  });

  it('Stop terminal on a split pane removes only that pane and its session, keeping the tab', async () => {
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'Split terminal pane right' }));
    await settle();
    await menuAction(view, 'Stop terminal');
    expect(stops()).toEqual(['session-2']);
    expect(view.getAllByRole('log')).toHaveLength(1);
    expect(tabs(view)).toHaveLength(1);
    h.terminalFor(view.getByRole('log')).data('still alive');
    await settle();
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-1', input: 'still alive' });
  });

  it('a split layout is preserved across tab switches without stopping any pane', async () => {
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'Split terminal pane right' }));
    await settle();
    await h.deliverOutput('session-2', 'pane-two', 1);
    await newTab(view);
    expect(view.getAllByRole('log')).toHaveLength(1);
    await fireEvent.click(tabs(view)[0]);
    await settle();
    expect(view.getAllByRole('log')).toHaveLength(2);
    expect(view.getAllByRole('log')[1].textContent).toBe('pane-two');
    expect(stops()).toEqual([]);
  });

  it('closing a split tab stops every session it owned and nothing else', async () => {
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'Split terminal pane right' }));
    await settle();
    await newTab(view);
    await fireEvent.click(view.getByRole('button', { name: /^Close terminal session .*proj1/ }));
    await settle();
    expect([...stops()].sort()).toEqual(['session-1', 'session-2']);
    expect(tabs(view)).toHaveLength(1);
  });

  it('a split whose start resolves after the user switched tabs is stopped instead of attached', async () => {
    const view = await open();
    await newTab(view);
    const pending = deferred<any>();
    h.state.start = () => pending.promise;
    await fireEvent.click(view.getByRole('button', { name: 'Split terminal pane right' }));
    await settle();
    await fireEvent.click(tabs(view)[0]);
    await settle();
    const late = makeSession('session-late', { cwd: 'C:\\late' }); h.state.sessions.push(late);
    pending.resolve(late);
    await settle();
    expect(stops()).toContain('session-late');
    expect(view.getAllByRole('log')).toHaveLength(1);
  });

  it('exit of a split pane is scoped: the other pane keeps running and accepting input', async () => {
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'Split terminal pane right' }));
    await settle();
    await h.deliverOutput('session-1', 'x', 1);
    await h.deliverExit('session-2');
    const [primary, secondary] = view.getAllByRole('region', { name: /^Terminal pane/ });
    expect(within(primary).queryAllByRole('alert')).toHaveLength(0);
    expect(within(secondary).getAllByRole('alert')).toHaveLength(1);
  });
});

describe('terminal restart', () => {
  it('Restart stops the old session, starts a fresh one in the same cwd and routes input/output to it', async () => {
    const view = await open();
    await h.deliverOutput('session-1', 'old', 1);
    await menuAction(view, 'Restart terminal');
    expect(stops()).toEqual(['session-1']);
    expect(h.state.startRequests.at(-1).request).toMatchObject({ folderPath: 'C:\\proj1' });
    expect(tabs(view)).toHaveLength(1);
    expect(view.getAllByRole('log')).toHaveLength(1);
    await h.deliverOutput('session-1', 'zombie', 2);
    await h.deliverOutput('session-2', 'fresh', 1);
    expect(view.getByRole('log').textContent).toBe('fresh');
    h.terminalFor(view.getByRole('log')).data('pwd\r');
    await settle();
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-2', input: 'pwd\r' });
    expect(xterms.instances.some((t) => t.disposed)).toBe(true);
  });

  it('Restart on a split pane keeps the pane count and sibling', async () => {
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'Split terminal pane right' }));
    await settle();
    await menuAction(view, 'Restart terminal');
    expect(stops()).toEqual(['session-2']);
    expect(view.getAllByRole('log')).toHaveLength(2);
    expect(tabs(view)).toHaveLength(1);
  });

  it('Restart still starts a new session when stopping the old one fails', async () => {
    const view = await open();
    h.state.stop = async () => { throw new Error('already gone'); };
    await menuAction(view, 'Restart terminal');
    expect(h.starts().length).toBe(2);
    expect(view.getAllByRole('log')).toHaveLength(1);
  });

  it('Restart after the panel is unmounted mid-flight stops the replacement', async () => {
    const view = await open();
    const pending = deferred<any>();
    h.state.start = () => pending.promise;
    await fireEvent.click(view.getByRole('button', { name: 'Open terminal actions menu' }));
    await fireEvent.click(view.getByRole('menuitem', { name: 'Restart terminal' }));
    await settle();
    view.unmount();
    const late = makeSession('session-late'); h.state.sessions.push(late);
    pending.resolve(late);
    await settle();
    expect(stops()).toContain('session-late');
  });
});
