import { fireEvent, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createTerminalHarness, makeSession, settle } from '../support/terminalHarness';
import { tauriMocks } from './setup';
import TerminalPanelSurface from '../../src/components/TerminalPanelSurface.svelte';

// Rendered coverage for the terminal autocomplete dropdown and the panel close button.
// Mocked IPC/xterm only: this is not native ConPTY or desktop Tauri certification.
//
// Test seams the implementation must honour (documented in the hand-off report):
//  - alternate buffer: the harness xterm double has no `buffer.alternate`; tests mark alt mode with
//    `term.buffer.active.type = 'alternate'` AND `term.buffer.alternate = term.buffer.active`.
//  - persisted history arrives via invoke('read_terminal_history'); the harness rejects unknown IPC, so an
//    unconfigured test doubles as the "IPC failure is silent" case.
//  - hide_terminal_panel is configured through h.state.extra.
const h = createTerminalHarness();
const open = () => h.openPanel(TerminalPanelSurface);
const click = async (el: Element) => { await fireEvent.click(el); await settle(); };
const type = async (term: any, text: string) => { term.data(text); await settle(); };
const submit = async (term: any, text: string) => { term.data(`${text}\r`); await settle(); };
const listboxName = 'Terminal suggestions';
const listbox = (view: any) => view.queryByRole('listbox', { name: listboxName });
const optionTexts = (view: any) => within(view.getByRole('listbox', { name: listboxName })).getAllByRole('option').map((o) => o.textContent ?? '');
const selected = (view: any) => within(view.getByRole('listbox', { name: listboxName })).getAllByRole('option').filter((o) => o.getAttribute('aria-selected') === 'true');
const writeInputs = () => h.writes().map((w: any) => w.input as string);

beforeEach(() => { vi.useFakeTimers(); h.install(); });
afterEach(() => { vi.clearAllTimers(); });

async function openWithHistory(commands: string[]) {
  const view = await open();
  const term = h.terminalFor(view.getByRole('log'));
  for (const command of commands) await submit(term, command);
  h.state.ledger.length = 0;
  return { view, term };
}

describe('dropdown visibility', () => {
  it('shows nothing before typing, then a listbox of options with nothing highlighted after typing', async () => {
    const { view, term } = await openWithHistory(['git status', 'git stash list']);
    expect(listbox(view)).toBeNull();
    await type(term, 'git st');
    const options = optionTexts(view);
    expect(options.length).toBeGreaterThan(0);
    expect(options.length).toBeLessThanOrEqual(8);
    expect(options[0]).toContain('git stash list');
    expect(selected(view)).toHaveLength(0);
    expect(within(listbox(view)).getAllByRole('option').every((o) => o.hasAttribute('aria-selected'))).toBe(true);
  });

  it('typing does not open a dropdown when nothing matches', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'qqqqzzzz');
    expect(listbox(view)).toBeNull();
  });

  it('hides when the input empties, and on submit', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git s');
    expect(listbox(view)).not.toBeNull();
    await type(term, '\u007f'.repeat(5));
    expect(listbox(view)).toBeNull();
    await type(term, 'git s');
    expect(listbox(view)).not.toBeNull();
    await type(term, '\r');
    expect(listbox(view)).toBeNull();
  });

  it('hides on Ctrl+C clearing the line', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git s');
    expect(listbox(view)).not.toBeNull();
    await type(term, '\u0003');
    expect(listbox(view)).toBeNull();
  });

  it('recomputes as input changes', async () => {
    const { view, term } = await openWithHistory(['git status', 'npm test']);
    await type(term, 'npm');
    expect(optionTexts(view).some((t) => t.includes('npm test'))).toBe(true);
    expect(optionTexts(view).some((t) => t.includes('git status'))).toBe(false);
  });

  it('is hidden while the alternate screen buffer is active', async () => {
    const { view, term } = await openWithHistory(['git status']);
    term.buffer.active.type = 'alternate';
    term.buffer.alternate = term.buffer.active;
    await type(term, 'git s');
    expect(listbox(view)).toBeNull();
  });

  it('closes when search opens', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git s');
    expect(listbox(view)).not.toBeNull();
    await click(view.getByRole('button', { name: 'Search terminal' }));
    expect(listbox(view)).toBeNull();
  });
});

describe('keyboard', () => {
  it('ArrowDown/ArrowUp move the highlight, wrap, and are consumed (never written to the PTY)', async () => {
    const { view, term } = await openWithHistory(['git status', 'git stash list']);
    await type(term, 'git st');
    const count = optionTexts(view).length;
    h.state.ledger.length = 0;

    expect(h.press(term, { key: 'ArrowDown' }).result).toBe(false);
    await settle();
    expect(selected(view)).toHaveLength(1);
    expect(within(listbox(view)).getAllByRole('option')[0].getAttribute('aria-selected')).toBe('true');

    expect(h.press(term, { key: 'ArrowUp' }).result).toBe(false);
    await settle();
    expect(within(listbox(view)).getAllByRole('option')[count - 1].getAttribute('aria-selected')).toBe('true');

    expect(h.press(term, { key: 'ArrowDown' }).result).toBe(false);
    await settle();
    expect(within(listbox(view)).getAllByRole('option')[0].getAttribute('aria-selected')).toBe('true');
    expect(selected(view)).toHaveLength(1);
    expect(h.writes()).toEqual([]);
  });

  it('arrow keys pass through to the shell when no dropdown is open', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    expect(h.press(term, { key: 'ArrowUp' }).result).toBe(true);
    expect(h.press(term, { key: 'ArrowDown' }).result).toBe(true);
  });

  it('Enter with a highlight replaces the typed line and runs it in one write, closing the list', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git st');
    h.state.ledger.length = 0;
    h.press(term, { key: 'ArrowDown' }); await settle();
    const chosen = selected(view)[0].textContent ?? '';
    expect(chosen).toContain('git status');
    expect(h.press(term, { key: 'Enter' }).result).toBe(false);
    await settle();
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: `${'\u007f'.repeat('git st'.length)}git status\r` }]);
    expect(listbox(view)).toBeNull();
  });

  it('Enter on a mouse-hover highlight fills in only (no \r) and closes the list', async () => {
    const { view, term } = await openWithHistory(['git status', 'git stash list']);
    await type(term, 'git st');
    const options = within(listbox(view)).getAllByRole('option');
    await fireEvent.mouseMove(options[0], { clientX: 20, clientY: 20 });
    await settle();
    expect(selected(view)).toHaveLength(1);
    h.state.ledger.length = 0;
    expect(h.press(term, { key: 'Enter' }).result).toBe(false);
    await settle();
    expect(h.writes()).toHaveLength(1);
    const input = (h.writes()[0] as any).input as string;
    expect(input.startsWith('\u007f'.repeat('git st'.length))).toBe(true);
    expect(input.length).toBeGreaterThan('git st'.length);
    expect(input).not.toContain('\r');
    expect(listbox(view)).toBeNull();
  });

  it('after a hover highlight, ArrowDown makes the highlight keyboard-sourced so Enter runs it', async () => {
    const { view, term } = await openWithHistory(['git status', 'git stash list']);
    await type(term, 'git st');
    const options = within(listbox(view)).getAllByRole('option');
    await fireEvent.mouseMove(options[0], { clientX: 20, clientY: 20 });
    await settle();
    h.press(term, { key: 'ArrowDown' }); await settle();
    expect(selected(view)).toHaveLength(1);
    h.state.ledger.length = 0;
    expect(h.press(term, { key: 'Enter' }).result).toBe(false);
    await settle();
    expect(h.writes()).toHaveLength(1);
    const input = (h.writes()[0] as any).input as string;
    expect(input.startsWith('\u007f'.repeat('git st'.length))).toBe(true);
    expect(input.endsWith('\r')).toBe(true);
    expect(listbox(view)).toBeNull();
  });

  it('Enter on a highlight is a real submit: recorded in history, top-bar activity fires, and the next line starts fresh', async () => {
    h.state.extra.read_terminal_history = () => ['mvn test', 'npm test'];
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    const topBar = () => tauriMocks().emitTo.mock.calls.filter((c) => c[1] === 'terminal-panel:activity');
    await type(term, 'mvn t');
    expect(optionTexts(view).some((t) => t.includes('mvn test'))).toBe(true);
    h.state.ledger.length = 0;
    h.press(term, { key: 'ArrowDown' }); await settle();
    expect(h.press(term, { key: 'Enter' }).result).toBe(false);
    await settle();
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: `${'\u007f'.repeat('mvn t'.length)}mvn test\r` }]);
    expect(topBar().at(-1)).toEqual(['top-bar', 'terminal-panel:activity', { sessionId: 'session-1', active: true, completed: false }]);
    // Recorded as the submitted command (suggestion text), reachable from the context menu.
    await fireEvent.contextMenu(view.getByRole('log')); await settle();
    await click(within(view.getByRole('menu')).getByRole('menuitem', { name: 'Copy command' }));
    expect(h.state.clipboardWrites).toEqual(['mvn test']);
    // No pending accept / stale line: the next typing is a fresh line and opens fresh suggestions.
    await type(term, 'npm');
    expect(optionTexts(view).some((t) => t.includes('npm test'))).toBe(true);
    h.state.ledger.length = 0;
    h.press(term, { key: 'ArrowDown' }); await settle();
    expect(h.press(term, { key: 'Tab' }).result).toBe(false);
    await settle();
    expect(h.writes().length).toBe(1);
    const input = (h.writes()[0] as any).input as string;
    expect(input.startsWith('\u007f'.repeat('npm'.length) )).toBe(true);
    expect(input).not.toMatch(/^\u007f{4}/);
    expect(input).not.toContain('\r');
  });

  it('Enter-run shows in the recent commands menu and does not leave the list open', async () => {
    h.state.extra.read_terminal_history = () => ['docker ps'];
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    await type(term, 'dock');
    h.press(term, { key: 'ArrowDown' }); await settle();
    h.press(term, { key: 'Enter' }); await settle();
    expect(listbox(view)).toBeNull();
    await click(view.getByRole('button', { name: 'Open recent terminal commands' }));
    expect(within(view.getByRole('menu')).getAllByRole('menuitem').map((i) => i.textContent)[0]).toBe('docker ps');
  });

  it('Enter without a highlight passes through to the shell unchanged', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git st');
    expect(listbox(view)).not.toBeNull();
    h.state.ledger.length = 0;
    expect(h.press(term, { key: 'Enter' }).result).toBe(true);
    expect(h.writes()).toEqual([]);
  });

  it('Tab with a highlight accepts the suggestion without executing it', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git st');
    h.state.ledger.length = 0;
    h.press(term, { key: 'ArrowDown' }); await settle();
    expect(h.press(term, { key: 'Tab' }).result).toBe(false);
    await settle();
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: `${'\u007f'.repeat('git st'.length)}git status` }]);
    expect(writeInputs().join('')).not.toContain('\r');
    expect(listbox(view)).toBeNull();
  });

  it('Tab without a highlight passes through to the shell and hides the list', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git st');
    h.state.ledger.length = 0;
    expect(h.press(term, { key: 'Tab' }).result).toBe(true);
    await settle();
    expect(h.writes()).toEqual([]);
    expect(listbox(view)).toBeNull();
  });

  it('Escape dismisses the dropdown until the input text changes', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git st');
    h.state.ledger.length = 0;
    expect(h.press(term, { key: 'Escape' }).result).toBe(false);
    await settle();
    expect(listbox(view)).toBeNull();
    expect(h.writes()).toEqual([]);
    await type(term, 'a');
    expect(listbox(view)).not.toBeNull();
  });

  it('Escape with no dropdown still passes through to the shell', async () => {
    const view = await open();
    expect(h.press(h.terminalFor(view.getByRole('log')), { key: 'Escape' }).result).toBe(true);
  });

  it('dismissed state does not leak: after Escape, the next typed command shows suggestions again', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git st');
    h.press(term, { key: 'Escape' }); await settle();
    await type(term, '\u0003');
    await type(term, 'git st');
    expect(listbox(view)).not.toBeNull();
  });
});

describe('mouse', () => {
  it('clicking an option accepts it without executing, keeping terminal focus', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git st');
    h.state.ledger.length = 0;
    const option = within(listbox(view)).getByRole('option', { name: /git status/ });
    const notPrevented = await fireEvent.mouseDown(option);
    expect(notPrevented).toBe(false); // mousedown default prevented so xterm keeps focus
    await click(option);
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: `${'\u007f'.repeat('git st'.length)}git status` }]);
    expect(writeInputs().join('')).not.toContain('\r');
    expect(listbox(view)).toBeNull();
    expect(view.queryByRole('alert')).toBeNull();
  });

  it('hovering an option highlights it', async () => {
    const { view, term } = await openWithHistory(['git status', 'git stash list']);
    await type(term, 'git st');
    const options = within(listbox(view)).getAllByRole('option');
    await fireEvent.mouseMove(options[1]);
    await fireEvent.mouseEnter(options[1]);
    await settle();
    expect(within(listbox(view)).getAllByRole('option')[1].getAttribute('aria-selected')).toBe('true');
  });
});

describe('persisted shell history', () => {
  it('loads read_terminal_history once per mount and offers entries as suggestions', async () => {
    h.state.extra.read_terminal_history = () => ['docker ps', 'docker compose up'];
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    await type(term, 'dock');
    expect(optionTexts(view).some((t) => t.includes('docker ps'))).toBe(true);
    await type(term, 'e');
    await type(term, '\u007f');
    expect(h.calls('read_terminal_history')).toHaveLength(1);
  });

  it('a failing history IPC is silent: no error UI, catalog suggestions still work', async () => {
    h.state.extra.read_terminal_history = () => { throw new Error('boom'); };
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    await type(term, 'git ');
    expect(optionTexts(view).some((t) => t.includes('git status'))).toBe(true);
    expect(view.queryByRole('alert')).toBeNull();
  });
});

describe('close button', () => {
  it('Close terminal hides the panel without stopping any session', async () => {
    h.state.extra.hide_terminal_panel = () => undefined;
    const view = await open();
    await click(view.getByRole('button', { name: 'Close terminal' }));
    expect(h.calls('hide_terminal_panel')).toHaveLength(1);
    expect(h.calls('stop_stack_terminal')).toHaveLength(0);
    expect(h.state.sessions).toHaveLength(1);
  });

  it('is distinct from Close terminal search and works with no sessions', async () => {
    h.state.extra.hide_terminal_panel = () => undefined;
    const { render } = await import('@testing-library/svelte');
    const view = render(TerminalPanelSurface);
    await settle();
    await click(view.getByRole('button', { name: 'Close terminal' }));
    expect(h.calls('hide_terminal_panel')).toHaveLength(1);
  });

  it('a failing hide IPC is reported and keeps sessions alive', async () => {
    h.state.extra.hide_terminal_panel = () => { throw new Error('nope'); };
    const view = await open();
    await click(view.getByRole('button', { name: 'Close terminal' }));
    expect(h.calls('hide_terminal_panel')).toHaveLength(1);
    expect(h.calls('stop_stack_terminal')).toHaveLength(0);
    expect(view.getByRole('log')).toBeTruthy();
  });
});

describe('end-to-end keyboard and mouse flow', () => {
  it('keyboard run: type, navigate, Enter runs it, retype and Tab-fill, then click-fill without running', async () => {
    h.state.extra.read_terminal_history = () => ['git status', 'npm run dev'];
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    await type(term, 'git st');
    h.press(term, { key: 'ArrowDown' }); await settle();
    h.press(term, { key: 'ArrowDown' }); await settle();
    h.press(term, { key: 'ArrowUp' }); await settle();
    h.state.ledger.length = 0;
    const chosen = (selected(view)[0].textContent ?? '');
    expect(h.press(term, { key: 'Enter' }).result).toBe(false);
    await settle();
    expect(writeInputs()).toHaveLength(1);
    expect(writeInputs()[0].endsWith('\r')).toBe(true);
    expect(chosen.length).toBeGreaterThan(0);
    expect(listbox(view)).toBeNull();
    await type(term, 'npm r');
    expect(optionTexts(view).some((t) => t.includes('npm run dev'))).toBe(true);
    h.state.ledger.length = 0;
    const option = within(listbox(view)).getAllByRole('option').find((o) => (o.textContent ?? '').includes('npm run dev'))!;
    await fireEvent.mouseDown(option);
    await click(option);
    expect(writeInputs()).toEqual([`${'\u007f'.repeat('npm r'.length)}npm run dev`]);
    expect(listbox(view)).toBeNull();
  });

  it('type, navigate, escape, retype, accept with the mouse, then run the accepted line', async () => {
    const { view, term } = await openWithHistory(['git status', 'git stash list']);
    await type(term, 'git st');
    h.press(term, { key: 'ArrowDown' }); await settle();
    h.press(term, { key: 'ArrowDown' }); await settle();
    expect(selected(view)).toHaveLength(1);
    h.press(term, { key: 'Escape' }); await settle();
    expect(listbox(view)).toBeNull();
    await type(term, 'a');
    expect(selected(view)).toHaveLength(0);
    h.state.ledger.length = 0;
    const option = within(listbox(view)).getAllByRole('option')[0];
    const label = option.textContent ?? '';
    await fireEvent.mouseDown(option);
    await click(option);
    expect(writeInputs()).toHaveLength(1);
    expect(writeInputs()[0]).toMatch(/^\u007f{7}/);
    expect(writeInputs()[0]).not.toContain('\r');
    expect(label.length).toBeGreaterThan(0);
    expect(listbox(view)).toBeNull();
    expect(h.press(term, { key: 'Enter' }).result).toBe(true);
  });
});

describe('stale input tracking', () => {
  it('Tab without a highlight passes to the shell and hides the now-untrusted dropdown; arrows then pass through', async () => {
    const { view, term } = await openWithHistory(['cd Documents']);
    await type(term, 'cd Doc');
    expect(listbox(view)).not.toBeNull();
    expect(h.press(term, { key: 'Tab' }).result).toBe(true);
    await settle();
    expect(listbox(view)).toBeNull();
    h.state.ledger.length = 0;
    expect(h.press(term, { key: 'ArrowDown' }).result).toBe(true);
    await settle();
    expect(h.writes()).toEqual([]);
  });

  it('typed data containing an escape sequence (cursor-left) hides the dropdown', async () => {
    const { view, term } = await openWithHistory(['cd Documents']);
    await type(term, 'cd Doc');
    expect(listbox(view)).not.toBeNull();
    await type(term, '\u001b[D');
    expect(listbox(view)).toBeNull();
    expect(h.press(term, { key: 'ArrowDown' }).result).toBe(true);
  });

  it('after submit and fresh typing, the dropdown works again', async () => {
    const { view, term } = await openWithHistory(['cd Documents']);
    await type(term, 'cd Doc');
    h.press(term, { key: 'Tab' }); await settle();
    expect(listbox(view)).toBeNull();
    await type(term, '\r');
    await type(term, 'cd Doc');
    expect(listbox(view)).not.toBeNull();
    expect(h.press(term, { key: 'ArrowDown' }).result).toBe(false);
  });
});

describe('persisted history refresh', () => {
  it('mount and open make no history IPC; first typed character fetches once; later typing does not refetch', async () => {
    h.state.extra.read_terminal_history = () => ['docker ps'];
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    expect(h.calls('read_terminal_history')).toHaveLength(0);
    await type(term, 'd');
    expect(h.calls('read_terminal_history')).toHaveLength(1);
    await type(term, 'o');
    await type(term, 'c');
    expect(h.calls('read_terminal_history')).toHaveLength(1);
  });

  it('a later panel open refetches on the next typed character', async () => {
    let entries = ['docker ps'];
    h.state.extra.read_terminal_history = () => entries;
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    await type(term, 'doc');
    expect(h.calls('read_terminal_history')).toHaveLength(1);
    await type(term, '\u0003');
    entries = ['docker ps', 'docker build .'];
    await h.emit('terminal-panel:open');
    expect(h.calls('read_terminal_history')).toHaveLength(1);
    await type(term, 'doc');
    expect(h.calls('read_terminal_history')).toHaveLength(2);
    expect(optionTexts(view).some((t) => t.includes('docker build .'))).toBe(true);
  });

  it('a failed first load is retried on a later open', async () => {
    let fail = true;
    h.state.extra.read_terminal_history = () => { if (fail) throw new Error('disk'); return ['docker ps']; };
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    await type(term, 'doc');
    expect(h.calls('read_terminal_history')).toHaveLength(1);
    expect(listbox(view)).toBeNull();
    await type(term, '\u0003');
    fail = false;
    await h.emit('terminal-panel:open');
    await type(term, 'doc');
    expect(h.calls('read_terminal_history')).toHaveLength(2);
    expect(optionTexts(view).some((t) => t.includes('docker ps'))).toBe(true);
  });
});

describe('modifier and IME pass-through', () => {
  it.each([
    ['Ctrl+Enter', { key: 'Enter', ctrlKey: true }],
    ['Shift+Enter', { key: 'Enter', shiftKey: true }],
    ['Shift+ArrowDown', { key: 'ArrowDown', shiftKey: true }],
    ['composing Enter', { key: 'Enter', isComposing: true }]
  ])('%s with a highlight is not consumed and does not accept', async (_name, init) => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git st');
    h.press(term, { key: 'ArrowDown' }); await settle();
    expect(selected(view)).toHaveLength(1);
    h.state.ledger.length = 0;
    const before = selected(view).map((o) => o.id);
    expect(h.press(term, init as any).result).toBe(true);
    await settle();
    expect(h.writes()).toEqual([]);
    expect(selected(view).map((o) => o.id)).toEqual(before);
  });
});

describe('stationary pointer', () => {
  it('a mousemove at unchanged coordinates does not steal the highlight; real movement highlights', async () => {
    const { view, term } = await openWithHistory(['git status', 'git stash list']);
    await type(term, 'git st');
    const optionAt = (i: number) => within(listbox(view)).getAllByRole('option')[i];
    expect(within(listbox(view)).getAllByRole('option').length).toBeGreaterThan(2);
    await fireEvent.mouseMove(optionAt(1), { clientX: 10, clientY: 10 });
    await settle();
    expect(optionAt(1).getAttribute('aria-selected')).toBe('true');
    h.press(term, { key: 'ArrowDown' }); await settle();
    expect(optionAt(2).getAttribute('aria-selected')).toBe('true');
    await fireEvent.mouseMove(optionAt(1), { clientX: 10, clientY: 10 });
    await settle();
    expect(optionAt(2).getAttribute('aria-selected')).toBe('true');
    expect(optionAt(1).getAttribute('aria-selected')).not.toBe('true');
    await fireEvent.mouseMove(optionAt(1), { clientX: 11, clientY: 12 });
    await settle();
    expect(optionAt(1).getAttribute('aria-selected')).toBe('true');
  });
});

describe('aria-activedescendant', () => {
  it('the xterm helper textarea points at the highlighted option while open and drops it when closed', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    // The xterm double has no helper textarea; mirror what real xterm renders.
    const textarea = document.createElement('textarea');
    textarea.className = 'xterm-helper-textarea';
    term.element.append(textarea);
    await submit(term, 'git status');
    await type(term, 'git st');
    expect(textarea.getAttribute('aria-activedescendant')).toBeNull();
    h.press(term, { key: 'ArrowDown' }); await settle();
    const active = selected(view)[0];
    expect(active.id).toBeTruthy();
    expect(textarea.getAttribute('aria-activedescendant')).toBe(active.id);
    h.press(term, { key: 'Escape' }); await settle();
    expect(listbox(view)).toBeNull();
    expect(textarea.hasAttribute('aria-activedescendant')).toBe(false);
  });
});

describe('paste and unsynced input', () => {
  const paste = async (term: any, text: string) => {
    h.state.clipboardText = text;
    h.press(term, { key: 'v', ctrlKey: true });
    await settle();
  };

  it('pasting a plain fragment shows suggestions', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await paste(term, 'git st');
    expect(listbox(view)).not.toBeNull();
    expect(optionTexts(view).some((t) => t.includes('git status'))).toBe(true);
  });

  it('pasting text containing a tab hides the dropdown', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git st');
    expect(listbox(view)).not.toBeNull();
    await paste(term, 'a\tb');
    expect(listbox(view)).toBeNull();
  });

  it('pasting text with a trailing newline resets the line and hides the dropdown', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git st');
    await paste(term, 'x\n');
    expect(listbox(view)).toBeNull();
  });

  it('a cursor-moved submit does not record junk history', async () => {
    const { view, term } = await openWithHistory(['git status']);
    await type(term, 'git st');
    await type(term, '\u001b[D');
    await type(term, '\r');
    await type(term, 'git st');
    const options = listbox(view) ? optionTexts(view) : [];
    expect(options.some((t) => t.includes('[D') || t.includes('\u001b'))).toBe(false);
  });

  it('deleting a triple-click selection on an unsynced line does not re-enable the dropdown before Enter', async () => {
    const { view, term } = await openWithHistory(['git status']);
    const log = view.getByRole('log');
    await type(term, 'git st');
    await type(term, '\u001b[D');
    expect(listbox(view)).toBeNull();
    await fireEvent.mouseDown(log, { detail: 3 });
    await settle();
    h.press(term, { key: 'Backspace' });
    await settle();
    expect(listbox(view)).toBeNull();
    await type(term, 'git st');
    expect(listbox(view)).toBeNull();
    await type(term, '\r');
    await type(term, 'git st');
    expect(listbox(view)).not.toBeNull();
  });
});

// The suggestion line must come from what the shell actually drew in the xterm buffer, not from a guess about
// what the typed bytes did. The harness xterm double exposes `lines` plus buffer.active.{baseY,cursorX,cursorY};
// `echo` mimics PSReadLine redrawing the prompt row and then PTY output being parsed (which fires the double's
// onWriteParsed). `armPrompt` places the cursor at the input start, as when a fresh prompt has just been drawn.
describe('real line from buffer', () => {
  const PROMPT = 'PS> ';
  const DEL = '\u007f';
  const armPrompt = (term: any) => {
    term.lines[0] = PROMPT;
    term.buffer.active.baseY = 0;
    term.buffer.active.cursorY = 0;
    term.buffer.active.cursorX = PROMPT.length;
  };
  const echo = async (term: any, text: string, cursorBackFromEnd = 0) => {
    term.lines[0] = PROMPT + text;
    term.buffer.active.cursorY = 0;
    term.buffer.active.cursorX = PROMPT.length + text.length - cursorBackFromEnd;
    await h.deliverOutput('session-1', '.');
  };
  const copyCommand = async (view: any) => {
    await fireEvent.contextMenu(view.getByRole('log')); await settle();
    const item = within(view.getByRole('menu')).getByRole('menuitem', { name: 'Copy command' }) as HTMLButtonElement;
    if (!item.disabled) await click(item);
    await fireEvent.pointerDown(document.body); await settle();
  };

  it('Ctrl+A, Backspace, then typing: suggestions reflect the real line and Accept erases its real length', async () => {
    const { view, term } = await openWithHistory(['git status']);
    armPrompt(term);
    await type(term, 'git status');
    await echo(term, 'git status');
    await type(term, '\u0001');
    await type(term, DEL);
    await echo(term, '');
    await type(term, 'git s');
    await echo(term, 'git s');
    expect(listbox(view)).not.toBeNull();
    expect(optionTexts(view).some((t) => t.includes('git status'))).toBe(true);
    h.state.ledger.length = 0;
    h.press(term, { key: 'ArrowDown' }); await settle();
    expect(h.press(term, { key: 'Enter' }).result).toBe(false);
    await settle();
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: `${DEL.repeat(5)}git status\r` }]);
    expect(listbox(view)).toBeNull();
  });

  it('Tab completion: once the shell redraws the line, suggestions follow it and Accept erases the completed text', async () => {
    const { view, term } = await openWithHistory(['cd Documents\\Work']);
    armPrompt(term);
    await type(term, 'cd Doc');
    await echo(term, 'cd Doc');
    expect(h.press(term, { key: 'Tab' }).result).toBe(true);
    await echo(term, 'cd Documents');
    expect(listbox(view)).not.toBeNull();
    expect(optionTexts(view).some((t) => t.includes('cd Documents\\Work'))).toBe(true);
    h.state.ledger.length = 0;
    h.press(term, { key: 'ArrowDown' }); await settle();
    expect(h.press(term, { key: 'Tab' }).result).toBe(false);
    await settle();
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: `${DEL.repeat('cd Documents'.length)}cd Documents\\Work` }]);
  });

  it('fallback: when the buffer cannot confirm the line after Tab (cursor left the input row), the list stays hidden', async () => {
    const { view, term } = await openWithHistory(['cd Documents']);
    armPrompt(term);
    await type(term, 'cd Doc');
    await echo(term, 'cd Doc');
    expect(listbox(view)).not.toBeNull();
    h.press(term, { key: 'Tab' });
    term.lines[3] = 'unrelated output';
    term.buffer.active.cursorY = 3;
    term.buffer.active.cursorX = 4;
    await h.deliverOutput('session-1', '.');
    expect(listbox(view)).toBeNull();
  });

  it('Ctrl+Backspace (0x08) that removes a word: suggestions follow the real, shorter line', async () => {
    const { view, term } = await openWithHistory(['git commit -m x']);
    armPrompt(term);
    await type(term, 'git status');
    await echo(term, 'git status');
    await type(term, '\u0008');
    await echo(term, 'git ');
    expect(listbox(view)).not.toBeNull();
    expect(optionTexts(view).some((t) => t.includes('git commit -m x'))).toBe(true);
  });

  it('history recall with the list closed (Up): suggestions follow the recalled line', async () => {
    const { view, term } = await openWithHistory(['npm run dev --host']);
    armPrompt(term);
    expect(h.press(term, { key: 'ArrowUp' }).result).toBe(true);
    await type(term, '\u001b[A');
    await echo(term, 'npm run dev');
    expect(listbox(view)).not.toBeNull();
    expect(optionTexts(view).some((t) => t.includes('npm run dev --host'))).toBe(true);
  });

  it('cursor not at the end of the real line hides the list; returning to the end shows it again', async () => {
    const { view, term } = await openWithHistory(['git status']);
    armPrompt(term);
    await type(term, 'git st');
    await echo(term, 'git st');
    expect(listbox(view)).not.toBeNull();
    await echo(term, 'git st', 2);
    expect(listbox(view)).toBeNull();
    await echo(term, 'git st', 0);
    expect(listbox(view)).not.toBeNull();
  });

  it('alternate buffer: no dropdown and no crash while the full-screen app is active', async () => {
    const { view, term } = await openWithHistory(['git status']);
    armPrompt(term);
    term.buffer.active.type = 'alternate';
    term.buffer.alternate = term.buffer.active;
    await type(term, 'git st');
    await echo(term, 'git st');
    expect(listbox(view)).toBeNull();
  });

  it('a buffer without a readable line API falls back to tracked input without crashing', async () => {
    const { view, term } = await openWithHistory(['git status']);
    armPrompt(term);
    term.buffer.active.getLine = undefined;
    await type(term, 'git st');
    expect(listbox(view)).not.toBeNull();
    await h.deliverOutput('session-1', '.');
    expect(listbox(view)).not.toBeNull();
  });

  it('submitting a line the tracker cannot know (Tab-completed) records the real row text', async () => {
    const { view, term } = await openWithHistory([]);
    armPrompt(term);
    await type(term, 'git st');
    await echo(term, 'git st');
    h.press(term, { key: 'Tab' });
    await echo(term, 'git status');
    await type(term, '\r');
    await copyCommand(view);
    expect(h.state.clipboardWrites).toEqual(['git status']);
  });

  it('a cursor-moved submit records the real line, never escape-sequence junk', async () => {
    const { view, term } = await openWithHistory([]);
    armPrompt(term);
    await type(term, 'git st');
    await echo(term, 'git st');
    await type(term, '\u001b[D');
    await echo(term, 'git st', 1);
    await type(term, '\r');
    await copyCommand(view);
    expect(h.state.clipboardWrites).toEqual(['git st']);
  });

  it('triple-click select-and-delete uses the real line length on a Tab-completed line', async () => {
    const { view, term } = await openWithHistory([]);
    armPrompt(term);
    await type(term, 'git st');
    await echo(term, 'git st');
    h.press(term, { key: 'Tab' });
    await echo(term, 'git status');
    h.state.ledger.length = 0;
    await fireEvent.mouseDown(view.getByRole('log'), { detail: 3 });
    await settle();
    expect(term.select).toHaveBeenCalledWith(PROMPT.length, 0, 'git status'.length);
    expect(h.press(term, { key: 'Backspace' }).result).toBe(false);
    await settle();
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: DEL.repeat('git status'.length) }]);
  });

  it('non-prefix accept with a delayed two-step ConPTY echo keeps the list closed until the user types again', async () => {
    const dir = 'C:\\Users\\dev';
    h.state.sessions = [makeSession('session-1', { cwd: dir })];
    const { view, term } = await openWithHistory([]);
    armPrompt(term);
    await type(term, 'cd dev');
    await echo(term, 'cd dev');
    expect(optionTexts(view).some((t) => t.includes(`cd '${dir}'`))).toBe(true);
    h.state.ledger.length = 0;
    const option = within(listbox(view)).getAllByRole('option').find((o) => (o.textContent ?? '').includes(`cd '${dir}'`))!;
    await fireEvent.mouseDown(option);
    await click(option);
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: `${DEL.repeat('cd dev'.length)}cd '${dir}'` }]);
    expect(listbox(view)).toBeNull();
    // Step 1 of the echo: the shell has redrawn only part of the new text.
    await echo(term, "cd 'C:\\Us");
    expect(listbox(view)).toBeNull();
    // Step 2: the full accepted text.
    await echo(term, `cd '${dir}'`);
    expect(listbox(view)).toBeNull();
    // The user edits the accepted line: suggestions work again from the real line.
    await type(term, DEL);
    await echo(term, `cd '${dir}`);
    expect(listbox(view)).not.toBeNull();
  });

  it('triple-click select-and-delete with the cursor mid-line moves to End first, then erases the real length', async () => {
    const { view, term } = await openWithHistory([]);
    armPrompt(term);
    await type(term, 'git st');
    await echo(term, 'git st');
    h.press(term, { key: 'Tab' });
    await echo(term, 'git status', 3);
    h.state.ledger.length = 0;
    await fireEvent.mouseDown(view.getByRole('log'), { detail: 3 });
    await settle();
    expect(h.press(term, { key: 'Backspace' }).result).toBe(false);
    await settle();
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: `\u001b[F${DEL.repeat('git status'.length)}` }]);
  });
});
