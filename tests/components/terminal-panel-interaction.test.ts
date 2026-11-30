import { fireEvent, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { advance, createTerminalHarness, makeSession, settle, xterms } from '../support/terminalHarness';
import { headerAction, headerTrigger, openHeaderMenu } from '../support/terminalHeader';
import { tauriMocks } from './setup';
import TerminalPanelSurface from '../../src/components/TerminalPanelSurface.svelte';

const h = createTerminalHarness();
const open = () => h.openPanel(TerminalPanelSurface);
const click = async (el: Element) => { await fireEvent.click(el); await settle(); };
const liveSearchAddon = () => xterms.searchAddons.filter((a) => !a.dispose.mock.calls.length).at(-1);
const submit = async (term: any, text: string) => { term.data(`${text}\r`); await settle(); };

beforeEach(() => { vi.useFakeTimers(); h.install(); });
afterEach(() => { vi.clearAllTimers(); });

describe('search bar', () => {
  it('opens from the toolbar with the input focused, runs next/prev with the query, and ignores an empty query', async () => {
    const view = await open();
    await click(view.getByRole('button', { name: 'Search terminal' }));
    const input = view.getByRole('textbox', { name: 'Search terminal' }) as HTMLInputElement;
    expect(document.activeElement).toBe(input);
    const addon = liveSearchAddon();
    await click(view.getByRole('button', { name: 'Find next terminal search match' }));
    await click(view.getByRole('button', { name: 'Find previous terminal search match' }));
    expect(addon.findNext).not.toHaveBeenCalled();
    expect(addon.findPrevious).not.toHaveBeenCalled();
    await fireEvent.input(input, { target: { value: 'needle' } });
    await click(view.getByRole('button', { name: 'Find next terminal search match' }));
    await click(view.getByRole('button', { name: 'Find previous terminal search match' }));
    expect(addon.findNext).toHaveBeenCalledWith('needle');
    expect(addon.findPrevious).toHaveBeenCalledWith('needle');
  });

  it('Enter in the input finds the next match', async () => {
    const view = await open();
    await click(view.getByRole('button', { name: 'Search terminal' }));
    const input = view.getByRole('textbox', { name: 'Search terminal' });
    await fireEvent.input(input, { target: { value: 'abc' } });
    await fireEvent.submit(input.closest('form')!);
    expect(liveSearchAddon().findNext).toHaveBeenCalledWith('abc');
  });

  it('closing clears the query and returns focus to the terminal', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    await click(view.getByRole('button', { name: 'Search terminal' }));
    await fireEvent.input(view.getByRole('textbox', { name: 'Search terminal' }), { target: { value: 'abc' } });
    term.focus.mockClear();
    await click(view.getByRole('button', { name: 'Close terminal search' }));
    expect(view.queryByRole('textbox', { name: 'Search terminal' })).toBeNull();
    expect(term.focus).toHaveBeenCalled();
    await click(view.getByRole('button', { name: 'Search terminal' }));
    expect((view.getByRole('textbox', { name: 'Search terminal' }) as HTMLInputElement).value).toBe('');
  });

  it('Ctrl+F in the terminal opens search; Escape in the terminal closes it and refocuses', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    expect(h.press(term, { key: 'f', ctrlKey: true }).result).toBe(false);
    await settle();
    expect(view.getByRole('textbox', { name: 'Search terminal' })).toBeTruthy();
    term.focus.mockClear();
    expect(h.press(term, { key: 'Escape' }).result).toBe(false);
    await settle();
    expect(view.queryByRole('textbox', { name: 'Search terminal' })).toBeNull();
    expect(term.focus).toHaveBeenCalled();
  });

  it('Escape with search closed passes through to the shell', async () => {
    const view = await open();
    expect(h.press(h.terminalFor(view.getByRole('log')), { key: 'Escape' }).result).toBe(true);
  });
});

describe('header menus', () => {
  const MENUS = [['session'], ['split'], ['recent'], ['cwd']] as const;

  it.each(MENUS)('Escape closes the %s menu from an item and returns focus to its trigger', async (name) => {
    const view = await open();
    const trigger = headerTrigger(view, name);
    const menu = await openHeaderMenu(view, name);
    const items = within(menu).getAllByRole('menuitem');
    expect(items.length).toBeGreaterThan(0);
    const item = items[0] as HTMLElement;
    item.focus();
    await fireEvent.keyDown(item, { key: 'Escape' });
    await settle();
    expect(view.queryByRole('menu')).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it.each(MENUS)('Escape on the %s trigger itself closes the open menu and keeps focus there', async (name) => {
    const view = await open();
    const trigger = headerTrigger(view, name);
    await openHeaderMenu(view, name);
    trigger.focus();
    await fireEvent.keyDown(trigger, { key: 'Escape' });
    await settle();
    expect(view.queryByRole('menu')).toBeNull();
    expect(document.activeElement).toBe(trigger);
  });

  it.each(MENUS)('Escape on the %s trigger with its menu closed does not open or consume anything', async (name) => {
    const view = await open();
    const trigger = headerTrigger(view, name);
    trigger.focus();
    const bubbled = vi.fn();
    document.body.addEventListener('keydown', bubbled);
    try {
      const notCancelled = await fireEvent.keyDown(trigger, { key: 'Escape' });
      expect(notCancelled).toBe(true);
      expect(bubbled).toHaveBeenCalledTimes(1);
      expect(bubbled.mock.calls[0][0].defaultPrevented).toBe(false);
    } finally {
      document.body.removeEventListener('keydown', bubbled);
    }
    expect(view.queryByRole('menu')).toBeNull();
    expect(trigger.getAttribute('aria-expanded')).toBe('false');
  });

  it('triggers expose haspopup=menu and track aria-expanded', async () => {
    const view = await open();
    for (const name of ['session', 'split', 'recent', 'cwd'] as const) {
      const trigger = headerTrigger(view, name);
      expect(trigger.getAttribute('aria-haspopup')).toBe('menu');
      expect(trigger.getAttribute('aria-expanded')).toBe('false');
      await openHeaderMenu(view, name);
      expect(trigger.getAttribute('aria-expanded')).toBe('true');
      await click(trigger);
      expect(view.queryByRole('menu')).toBeNull();
      expect(trigger.getAttribute('aria-expanded')).toBe('false');
    }
  });

  it('only one header menu is open at a time across all four menus', async () => {
    const view = await open();
    const order = ['session', 'split', 'recent', 'cwd', 'session', 'cwd', 'split', 'recent'] as const;
    for (const name of order) {
      await openHeaderMenu(view, name);
      expect(view.getAllByRole('menu')).toHaveLength(1);
      expect(headerTrigger(view, name).getAttribute('aria-expanded')).toBe('true');
      for (const other of ['session', 'split', 'recent', 'cwd'] as const) {
        if (other !== name) expect(headerTrigger(view, other).getAttribute('aria-expanded')).toBe('false');
      }
    }
  });

  it.each(MENUS)('closes the %s menu on an outside pointerdown but not on a pointerdown inside it', async (name) => {
    const view = await open();
    const menu = await openHeaderMenu(view, name);
    const inside = within(menu).getAllByRole('menuitem')[0];
    await fireEvent.pointerDown(inside);
    expect(view.queryByRole('menu')).not.toBeNull();
    await fireEvent.pointerDown(document.body);
    expect(view.queryByRole('menu')).toBeNull();
  });

  it.each([['New tab'], ['Split pane right'], ['Split pane down'], ['Rename session'], ['Files'], ['External terminal'], ['VS Code'], ['Git workbench']])('choosing "%s" runs it and closes the menu', async (name) => {
    vi.spyOn(window, 'prompt').mockReturnValue(null);
    const view = await open();
    await headerAction(view, name);
    expect(view.queryByRole('menu')).toBeNull();
  });

  it('Git workbench runs git status in the terminal (old "Run Git status" mislabel is gone)', async () => {
    const view = await open();
    await openHeaderMenu(view, 'cwd');
    expect(view.queryByRole('menuitem', { name: /Run Git status/ })).toBeNull();
    await click(view.getByRole('menuitem', { name: /^Git workbench/ }));
    expect(view.queryByRole('menu')).toBeNull();
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-1', input: 'git status --short\r' });
  });

  it('Open-cwd-in menu lists Files, External terminal, VS Code, Git workbench under the active cwd and calls the matching IPC', async () => {
    const view = await open();
    const menu = within(await openHeaderMenu(view, 'cwd'));
    expect(menu.getByText(/C:\\dev/)).toBeTruthy();
    expect(menu.getAllByRole('menuitem').map((item) => item.textContent?.trim())).toEqual(['Files', 'External terminal', 'VS Code', 'Git workbench']);
    await click(menu.getByRole('menuitem', { name: /^Files/ }));
    await headerAction(view, 'External terminal');
    await headerAction(view, 'VS Code');
    expect(h.calls('reveal_stack_item')[0].args).toEqual({ path: 'C:\\dev' });
    expect(h.calls('open_stack_terminal_here')[0].args).toEqual({ path: 'C:\\dev' });
    expect(h.calls('open_stack_folder_in_vscode')[0].args).toEqual({ path: 'C:\\dev' });
  });

  it('cwd-dependent menu items and Close pane are disabled until a terminal with a cwd exists; New tab stays enabled', async () => {
    const view = (await import('@testing-library/svelte')).render(TerminalPanelSurface);
    await settle();
    const cwdMenu = within(await openHeaderMenu(view, 'cwd'));
    for (const name of ['Files', 'External terminal', 'VS Code']) {
      expect((cwdMenu.getByRole('menuitem', { name: new RegExp(`^${name}`) }) as HTMLButtonElement).disabled).toBe(true);
    }
    const splitMenu = within(await openHeaderMenu(view, 'split'));
    expect((splitMenu.getByRole('menuitem', { name: /^Close pane/ }) as HTMLButtonElement).disabled).toBe(true);
    expect((splitMenu.getByRole('menuitem', { name: /^New tab/ }) as HTMLButtonElement).disabled).toBe(false);
    expect((view.getByRole('button', { name: 'New terminal tab' }) as HTMLButtonElement).disabled).toBe(false);
  });

  it('Close pane in the new/split menu closes the focused pane', async () => {
    const view = await open();
    await headerAction(view, 'Split pane right');
    expect(view.getAllByRole('log')).toHaveLength(2);
    await headerAction(view, 'Close pane');
    expect(view.getAllByRole('log')).toHaveLength(1);
  });
});

describe('recent commands menu', () => {
  it('lists submitted commands newest first without duplicates and re-runs one on click', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    await submit(term, 'git status');
    await submit(term, 'npm test');
    await submit(term, 'git status');
    await click(view.getByRole('button', { name: 'Open recent terminal commands' }));
    const items = within(view.getByRole('menu')).getAllByRole('menuitem').map((i) => i.textContent);
    expect(items.slice(0, 2)).toEqual(['git status', 'npm test']);
    h.state.ledger.length = 0;
    await click(within(view.getByRole('menu')).getByRole('menuitem', { name: 'npm test' }));
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: 'npm test\r' }]);
  });

  it('empty history says so, and directories re-enter via a quoted cd', async () => {
    h.state.sessions = [makeSession('quote', { cwd: "C:\\it's here" })];
    const view = await open();
    await click(view.getByRole('button', { name: 'Open recent terminal commands' }));
    const menu = within(view.getByRole('menu'));
    expect(menu.getByText('No commands yet')).toBeTruthy();
    await click(menu.getByRole('menuitem', { name: "C:\\it's here" }));
    expect(h.writes().at(-1)).toEqual({ sessionId: 'quote', input: "cd 'C:\\it''s here'\r" });
  });
});

describe('copy, paste and the context menu', () => {
  it('Ctrl+C copies a selection and is swallowed; without a selection it passes through as SIGINT', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    expect(h.press(term, { key: 'c', ctrlKey: true }).result).toBe(true);
    expect(h.state.clipboardWrites).toEqual([]);
    term.selection = 'picked text';
    const { result, event } = h.press(term, { key: 'c', ctrlKey: true });
    await settle();
    expect(result).toBe(false);
    expect(event.preventDefault).toHaveBeenCalled();
    expect(h.state.clipboardWrites).toEqual(['picked text']);
    expect(h.writes()).toEqual([]);
  });

  it('Ctrl+V pastes the clipboard through the write path and suppresses native paste', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    h.state.clipboardText = 'pasted line';
    const { result, event } = h.press(term, { key: 'v', ctrlKey: true });
    await settle();
    expect(result).toBe(false);
    expect(event.preventDefault).toHaveBeenCalled();
    expect(event.stopPropagation).toHaveBeenCalled();
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: 'pasted line' }]);
  });

  it('an empty or unreadable clipboard writes nothing', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    h.press(term, { key: 'v', ctrlKey: true }); await settle();
    (navigator.clipboard.readText as any).mockRejectedValueOnce(new Error('denied'));
    h.state.clipboardText = 'ignored';
    h.press(term, { key: 'v', ctrlKey: true }); await settle();
    expect(h.writes()).toEqual([]);
  });

  it('context menu opens at the pointer, Copy is gated on a selection, and Paste/Copy close it', async () => {
    const view = await open();
    const log = view.getByRole('log');
    const term = h.terminalFor(log);
    await fireEvent.contextMenu(log, { clientX: 20, clientY: 30 });
    await settle();
    let menu = within(view.getByRole('menu'));
    expect((menu.getByRole('menuitem', { name: 'Copy' }) as HTMLButtonElement).disabled).toBe(true);
    h.state.clipboardText = 'from menu';
    await click(menu.getByRole('menuitem', { name: 'Paste' }));
    expect(view.queryByRole('menu')).toBeNull();
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: 'from menu' }]);
    term.selection = 'sel';
    await fireEvent.contextMenu(log, { clientX: 20, clientY: 30 });
    await settle();
    menu = within(view.getByRole('menu'));
    await click(menu.getByRole('menuitem', { name: 'Copy' }));
    expect(h.state.clipboardWrites).toEqual(['sel']);
    expect(view.queryByRole('menu')).toBeNull();
  });

  it('context menu closes on an outside pointerdown', async () => {
    const view = await open();
    await fireEvent.contextMenu(view.getByRole('log'), { clientX: 5, clientY: 5 });
    await settle();
    expect(view.getByRole('menu')).toBeTruthy();
    await fireEvent.pointerDown(document.body);
    expect(view.queryByRole('menu')).toBeNull();
  });

  it('context-menu command actions follow the submitted command: copy it, rerun it', async () => {
    const view = await open();
    const log = view.getByRole('log');
    await fireEvent.contextMenu(log); await settle();
    expect((within(view.getByRole('menu')).getByRole('menuitem', { name: 'Copy command' }) as HTMLButtonElement).disabled).toBe(true);
    await fireEvent.pointerDown(document.body);
    await submit(h.terminalFor(log), 'dotnet build');
    h.state.ledger.length = 0;
    await fireEvent.contextMenu(log); await settle();
    await click(within(view.getByRole('menu')).getByRole('menuitem', { name: 'Copy command' }));
    expect(h.state.clipboardWrites).toEqual(['dotnet build']);
    await fireEvent.contextMenu(log); await settle();
    await click(within(view.getByRole('menu')).getByRole('menuitem', { name: 'Rerun command' }));
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-1', input: 'dotnet build\r' });
  });

  it('triple-click selects the typed input and Backspace then erases exactly that many characters', async () => {
    const view = await open();
    const log = view.getByRole('log');
    const term = h.terminalFor(log);
    term.data('abc'); await settle();
    h.state.ledger.length = 0;
    await fireEvent.mouseDown(log, { detail: 3 });
    await settle();
    expect(term.select).toHaveBeenCalledWith(expect.any(Number), expect.any(Number), 3);
    const { result } = h.press(term, { key: 'Backspace' });
    await settle();
    expect(result).toBe(false);
    expect(term.clearSelection).toHaveBeenCalled();
    expect(h.writes()).toEqual([{ sessionId: 'session-1', input: '\u007f\u007f\u007f' }]);
  });

  it('Backspace without a typed-input selection is left to the shell', async () => {
    const view = await open();
    expect(h.press(h.terminalFor(view.getByRole('log')), { key: 'Backspace' }).result).toBe(true);
  });
});

describe('quick select and link activation', () => {
  const withBuffer = async (lines: string[]) => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    term.lines = lines;
    return { view, term };
  };

  it('lists detected targets from the terminal buffer and opens a URL in a new noopener window', async () => {
    const open_ = vi.spyOn(window, 'open').mockReturnValue(null);
    const { view } = await withBuffer(['server at https://example.com/app ready']);
    await click(view.getByRole('button', { name: 'Open terminal Quick Select' }));
    await click(view.getByRole('button', { name: 'Open Quick Select target https://example.com/app' }));
    expect(open_).toHaveBeenCalledWith('https://example.com/app', '_blank', 'noopener,noreferrer');
    expect(view.queryByRole('listbox', { name: 'Quick Select targets' })).toBeNull();
  });

  it('opens a Windows path through the shell open IPC', async () => {
    const { view } = await withBuffer(['error in C:\\dev\\src\\main.rs']);
    await click(view.getByRole('button', { name: 'Open terminal Quick Select' }));
    await click(view.getByRole('button', { name: /^Open Quick Select target C:\\dev\\src\\main\.rs/ }));
    expect(h.calls('open_stack_item').map((c) => c.args)).toEqual([{ path: expect.stringContaining('main.rs') }]);
  });

  it('a git hash target copies instead of opening', async () => {
    const { view } = await withBuffer(['commit 1a2b3c4d5e6f']);
    await click(view.getByRole('button', { name: 'Open terminal Quick Select' }));
    await click(view.getByRole('button', { name: /Open Quick Select target 1a2b3c4d5e6f/ }));
    expect(h.state.clipboardWrites).toContain('1a2b3c4d5e6f');
    expect(h.calls('open_stack_item')).toHaveLength(0);
  });

  it('shows an empty state, toggles closed, and Escape in the terminal closes it', async () => {
    const { view, term } = await withBuffer(['nothing interesting']);
    const toggle = view.getByRole('button', { name: 'Open terminal Quick Select' });
    await click(toggle);
    expect(within(view.getByRole('listbox', { name: 'Quick Select targets' })).getByText('No targets')).toBeTruthy();
    await click(toggle);
    expect(view.queryByRole('listbox')).toBeNull();
    await click(toggle);
    expect(h.press(term, { key: 'Escape' }).result).toBe(false);
    await settle();
    expect(view.queryByRole('listbox')).toBeNull();
  });

  it('while Quick Select is open, a label key activates that target and other keys do not reach the shell', async () => {
    const open_ = vi.spyOn(window, 'open').mockReturnValue(null);
    const { view, term } = await withBuffer(['go to https://example.com/x']);
    await click(view.getByRole('button', { name: 'Open terminal Quick Select' }));
    expect(h.press(term, { key: 'z' }).result).toBe(false);
    expect(open_).not.toHaveBeenCalled();
    const label = view.getByRole('listbox').querySelector('kbd')!.textContent!;
    expect(h.press(term, { key: label }).result).toBe(false);
    await settle();
    expect(open_).toHaveBeenCalledWith('https://example.com/x', '_blank', 'noopener,noreferrer');
  });

  it('context menu entry "Quick Select target" opens the same list', async () => {
    const { view } = await withBuffer(['visit http://localhost:5173/']);
    await fireEvent.contextMenu(view.getByRole('log')); await settle();
    await click(within(view.getByRole('menu')).getByRole('menuitem', { name: 'Quick Select target' }));
    expect(view.getAllByRole('button', { name: /Open Quick Select target .*localhost:5173/ }).length).toBeGreaterThan(0);
    expect(view.queryByRole('menu')).toBeNull();
  });
});

describe('shell integration, command navigation and top-bar activity', () => {
  const topBarCalls = () => tauriMocks().emitTo.mock.calls.filter((c) => c[1] === 'terminal-panel:activity');

  it('Ctrl+ArrowUp/Down scroll to earlier/later submitted commands (Alt+Arrow is pane focus now)', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    term.buffer.active.cursorY = 3; await submit(term, 'one');
    term.buffer.active.cursorY = 7; await submit(term, 'two');
    expect(h.press(term, { key: 'ArrowUp', ctrlKey: true }).result).toBe(false);
    expect(term.scrollToLine).toHaveBeenLastCalledWith(3);
    expect(h.press(term, { key: 'ArrowDown', ctrlKey: true }).result).toBe(false);
    expect(term.scrollToLine).toHaveBeenLastCalledWith(7);
  });

  it('a long-running animated command signals the top bar on submit and on output, and completes on the end marker', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    await submit(term, 'mvn test');
    expect(topBarCalls().at(-1)).toEqual(['top-bar', 'terminal-panel:activity', { sessionId: 'session-1', active: true, completed: false }]);
    const before = topBarCalls().length;
    await h.deliverOutput('session-1', 'Compiling...', 1);
    expect(topBarCalls().length).toBe(before + 1);
    term.oscHandlers.get(133)!('D;0');
    await settle();
    expect(topBarCalls().at(-1)![2]).toEqual({ sessionId: 'session-1', active: false, completed: true });
  });

  it('ordinary commands never signal the top bar', async () => {
    const view = await open();
    await submit(h.terminalFor(view.getByRole('log')), 'dir');
    await h.deliverOutput('session-1', 'listing', 1);
    expect(topBarCalls()).toHaveLength(0);
  });

  it('terminal exit clears a pending top-bar activity without marking it completed', async () => {
    const view = await open();
    await submit(h.terminalFor(view.getByRole('log')), 'claude');
    await h.deliverExit('session-1');
    expect(topBarCalls().at(-1)![2]).toEqual({ sessionId: 'session-1', active: false, completed: false });
  });

  it('prompt/command markers do not change visible output or throw on malformed sequences', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    for (const data of ['A', 'B', 'C', 'D;1', '', 'garbage']) term.oscHandlers.get(133)!(data);
    await settle();
    expect(view.getByRole('log').textContent).toBe('');
  });
});


describe('shell integration parser registration and command output', () => {
  it('registers OSC 133, 1337 and 633 handlers and disposes them when the panel unmounts', async () => {
    const view = await open();
    const term = h.terminalFor(view.getByRole('log'));
    expect([...term.oscHandlers.keys()].sort((a, b) => a - b)).toEqual([133, 633, 1337]);
    view.unmount();
    await settle();
    expect(term.oscHandlers.size).toBe(0);
  });

  it('Copy command output copies the buffer lines between the output start and the end marker', async () => {
    const view = await open();
    const log = view.getByRole('log');
    const term = h.terminalFor(log);
    term.lines = ['PS> build', 'out line 1', 'out line 2'];
    term.buffer.active.cursorY = 0;
    await submit(term, 'build');
    term.buffer.active.cursorY = 1;
    term.oscHandlers.get(133)!('C');
    term.buffer.active.cursorY = 2;
    term.oscHandlers.get(133)!('D;0');
    await settle();
    await fireEvent.contextMenu(log); await settle();
    await click(within(view.getByRole('menu')).getByRole('menuitem', { name: 'Copy command output' }));
    expect(h.state.clipboardWrites).toEqual(['out line 1\nout line 2']);
  });

  it('Copy command output is disabled before any command has run', async () => {
    const view = await open();
    await fireEvent.contextMenu(view.getByRole('log')); await settle();
    expect((within(view.getByRole('menu')).getByRole('menuitem', { name: 'Copy command output' }) as HTMLButtonElement).disabled).toBe(true);
  });
});

describe('unmount hygiene for interaction state', () => {
  it('leaves no open-menu document listeners or timers behind after unmounting with menus and search open', async () => {
    const view = await open();
    await openHeaderMenu(view, 'cwd');
    await click(view.getByRole('button', { name: 'Search terminal' }));
    view.unmount();
    await advance(10000);
    expect(vi.getTimerCount()).toBe(0);
    expect(h.totalListeners()).toBe(0);
  });
});
