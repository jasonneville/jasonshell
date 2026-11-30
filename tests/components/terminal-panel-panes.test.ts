// Pane close buttons, geometric Alt+Arrow pane focus, and customizable/visible terminal keybindings (panel surface).
// Layout used throughout: A | [B over C]  -> sessions session-1 | session-2 over session-3, C focused after the splits.
import { fireEvent, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createTerminalHarness, makeSession, settle } from '../support/terminalHarness';
import { createUiStateIpc, type UiStateIpc } from '../support/uiStateIpc';
import { TerminalPanelController } from '../../src/features/terminal/TerminalPanelController.svelte';
import TerminalPanelSurface from '../../src/components/TerminalPanelSurface.svelte';
import { SHELL_PREFERENCES_STORAGE_KEY } from '../../src/lib/shellPreferences';

const h = createTerminalHarness();
let rust: UiStateIpc;

function distinctSessions() {
  h.state.start = async () => {
    const n = h.state.nextNumber++;
    const s = makeSession(`session-${n}`, { cwd: `C:\\proj${n}` });
    h.state.sessions.push(s);
    return s;
  };
}
const open = () => h.openPanel(TerminalPanelSurface);
const regions = (view: any) => view.getAllByRole('region', { name: /^Terminal pane/ }) as HTMLElement[];
const closeButtonOf = (region: HTMLElement) => within(region).getByRole('button', { name: /^Close terminal pane/ });
const focusedIndex = (view: any) => regions(view).findIndex((region) => region.classList.contains('focused'));
const stops = () => h.calls('stop_stack_terminal').map((c) => c.args.sessionId);
const termOf = (view: any, index: number) => h.terminalFor(within(regions(view)[index]).getByRole('log'));
const tabs = (view: any) => view.getAllByRole('tab') as HTMLElement[];

async function splitRight(view: any) { await fireEvent.click(view.getByRole('button', { name: 'Split terminal pane right' })); await settle(); }
async function splitDown(view: any) { await fireEvent.click(view.getByRole('button', { name: 'Split terminal pane down' })); await settle(); }
/** A | [B over C], C active. */
async function openLShape() {
  const view = await open();
  await splitRight(view);
  await splitDown(view);
  expect(regions(view)).toHaveLength(3);
  return view;
}
const alt = (key: string) => ({ key, altKey: true });

beforeEach(() => {
  vi.useFakeTimers();
  localStorage.removeItem(SHELL_PREFERENCES_STORAGE_KEY);
  h.install();
  distinctSessions();
  // Preferences reach the panel through the ui-state feed, like in the real app.
  rust = createUiStateIpc(undefined, 'terminal-panel');
  for (const [command, handler] of Object.entries(rust.handlers)) h.state.extra[command] = handler;
});
afterEach(() => { vi.clearAllTimers(); localStorage.removeItem(SHELL_PREFERENCES_STORAGE_KEY); });

describe('pane close buttons', () => {
  it('every pane chrome has its own named close button after split right then split down', async () => {
    const view = await openLShape();
    for (const region of regions(view)) {
      const chrome = region.querySelector('.terminal-pane-chrome') as HTMLElement;
      expect(chrome).not.toBeNull();
      const button = within(chrome).getByRole('button', { name: /^Close terminal pane\b/ });
      expect(button.getAttribute('title')).toContain('Close pane');
      expect(button.getAttribute('title')).toContain('Ctrl+Shift+W');
    }
  });

  it('clicking X on a non-active pane closes only that pane, stops its session and keeps the active pane', async () => {
    const view = await openLShape();
    expect(focusedIndex(view)).toBe(2);
    await fireEvent.click(closeButtonOf(regions(view)[1]));
    await settle();
    expect(stops()).toEqual(['session-2']);
    expect(regions(view)).toHaveLength(2);
    expect(tabs(view)).toHaveLength(1);
    expect(focusedIndex(view)).toBe(1); // C, now the second remaining pane
    h.terminalFor(view.getAllByRole('log')[1]).data('still-c');
    await settle();
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-3', input: 'still-c' });
  });

  it('clicking X on the first pane while another is active keeps the active pane and stops only the first session', async () => {
    const view = await openLShape();
    await fireEvent.click(closeButtonOf(regions(view)[0]));
    await settle();
    expect(stops()).toEqual(['session-1']);
    expect(regions(view)).toHaveLength(2);
    expect(focusedIndex(view)).toBe(1);
    expect(tabs(view)).toHaveLength(1);
  });

  it('clicking X on the active pane stops it and focuses its neighbour, which then receives input', async () => {
    const view = await openLShape();
    await fireEvent.click(closeButtonOf(regions(view)[2]));
    await settle();
    expect(stops()).toEqual(['session-3']);
    expect(regions(view)).toHaveLength(2);
    expect(focusedIndex(view)).toBeGreaterThanOrEqual(0);
    expect(focusedIndex(view)).toBe(1); // B (above C) is the geometric neighbour
    h.terminalFor(view.getAllByRole('log')[1]).data('to-b');
    await settle();
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-2', input: 'to-b' });
  });

  it("X on the tab's primary pane closes only that pane: siblings and the tab survive and input moves to a remaining pane", async () => {
    const view = await openLShape();
    await fireEvent.click(closeButtonOf(regions(view)[0]));
    await settle();
    expect(stops()).toEqual(['session-1']);
    expect(regions(view)).toHaveLength(2);
    expect(tabs(view)).toHaveLength(1);
    expect(tabs(view)[0].getAttribute('aria-selected')).toBe('true');
    expect(focusedIndex(view)).toBeGreaterThanOrEqual(0);
    h.terminalFor(view.getAllByRole('log')[focusedIndex(view)]).data('after-primary');
    await settle();
    const last = h.writes().at(-1);
    expect(['session-2', 'session-3']).toContain(last.sessionId);
    expect(last.input).toBe('after-primary');
  });

  it('closing the primary pane with another tab present keeps the tab count and the tab position', async () => {
    const view = await open();
    await splitRight(view);
    await splitDown(view);
    await fireEvent.click(view.getByRole('button', { name: 'New terminal tab' }));
    await settle();
    expect(tabs(view)).toHaveLength(2);
    const labelBefore = tabs(view)[0].getAttribute('aria-label');
    await fireEvent.click(tabs(view)[0]);
    await settle();
    expect(regions(view)).toHaveLength(3);
    await fireEvent.click(closeButtonOf(regions(view)[0]));
    await settle();
    expect(stops()).toEqual(['session-1']);
    expect(tabs(view)).toHaveLength(2);
    // The first tab is still first and still selected; its label may follow the promoted session.
    expect(tabs(view)[0].getAttribute('aria-selected')).toBe('true');
    expect(tabs(view)[1].getAttribute('aria-label')).toMatch(/proj4/);
    expect(labelBefore).toMatch(/proj1/);
    expect(regions(view)).toHaveLength(2);
    // Hidden tab 2 is untouched and its session is not stopped.
    await fireEvent.click(tabs(view)[1]);
    await settle();
    expect(stops()).toEqual(['session-1']);
    expect(regions(view)).toHaveLength(1);
  });

  it('X on the only pane of a tab closes the tab (close-tab semantics)', async () => {
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'New terminal tab' }));
    await settle();
    expect(tabs(view)).toHaveLength(2);
    await fireEvent.click(tabs(view)[0]);
    await settle();
    expect(regions(view)).toHaveLength(1);
    await fireEvent.click(closeButtonOf(regions(view)[0]));
    await settle();
    expect(stops()).toEqual(['session-1']);
    expect(tabs(view)).toHaveLength(1);
    expect(tabs(view)[0].getAttribute('aria-selected')).toBe('true');
    expect(tabs(view)[0].getAttribute('aria-label')).toMatch(/proj2/);
  });

  it('closing a pane in one tab does not touch panes of another tab', async () => {
    const view = await open();
    await splitRight(view);
    await fireEvent.click(view.getByRole('button', { name: 'New terminal tab' }));
    await settle();
    await fireEvent.click(tabs(view)[0]);
    await settle();
    await fireEvent.click(closeButtonOf(regions(view)[0]));
    await settle();
    expect(stops()).toEqual(['session-1']);
    expect(tabs(view)).toHaveLength(2);
    expect(regions(view)).toHaveLength(1);
  });

  it('the X click does not leak into the terminal as input', async () => {
    const view = await openLShape();
    const writesBefore = h.writes().length;
    await fireEvent.click(closeButtonOf(regions(view)[1]));
    await settle();
    expect(h.writes().length).toBe(writesBefore);
  });
});

describe('closePane with a stale id', () => {
  it('closing an unknown pane id through the controller is a no-op: no stop call, no throw', async () => {
    const controller = new TerminalPanelController();
    expect(() => controller.closePane('pane-that-does-not-exist')).not.toThrow();
    await settle();
    expect(stops()).toEqual([]);
    await expect(controller.operations.closePane('pane-that-does-not-exist')).resolves.toBeUndefined();
    expect(stops()).toEqual([]);
  });
});

describe('directional pane focus with Alt+Arrow', () => {
  it('Alt+ArrowUp from the bottom-right pane focuses the top-right pane', async () => {
    const view = await openLShape();
    const result = h.press(termOf(view, 2), alt('ArrowUp')).result;
    await settle();
    expect(result).toBe(false);
    expect(focusedIndex(view)).toBe(1);
    termOf(view, 1).data('B');
    await settle();
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-2', input: 'B' });
  });

  it('Alt+ArrowLeft from a right-hand pane focuses the left pane; Alt+ArrowRight returns to the top-right pane', async () => {
    const view = await openLShape();
    h.press(termOf(view, 2), alt('ArrowLeft'));
    await settle();
    expect(focusedIndex(view)).toBe(0);
    h.press(termOf(view, 0), alt('ArrowRight'));
    await settle();
    expect(focusedIndex(view)).toBe(1);
  });

  it('Alt+ArrowDown from the top-right pane focuses the bottom-right pane', async () => {
    const view = await openLShape();
    h.press(termOf(view, 2), alt('ArrowUp'));
    await settle();
    h.press(termOf(view, 1), alt('ArrowDown'));
    await settle();
    expect(focusedIndex(view)).toBe(2);
  });

  it('with no pane above, Alt+ArrowUp is consumed, keeps focus and does not jump to a previous command', async () => {
    const view = await openLShape();
    h.press(termOf(view, 2), alt('ArrowUp'));
    await settle();
    const top = termOf(view, 1);
    top.buffer.active.cursorY = 4;
    top.data('one\r'); await settle();
    top.buffer.active.cursorY = 8;
    top.data('two\r'); await settle();
    top.scrollToLine.mockClear();
    const { result } = h.press(top, alt('ArrowUp'));
    await settle();
    expect(result).toBe(false);
    expect(focusedIndex(view)).toBe(1);
    expect(top.scrollToLine).not.toHaveBeenCalled();
  });

  it('Ctrl+ArrowUp now jumps to the previous command without moving pane focus', async () => {
    const view = await openLShape();
    const term = termOf(view, 2);
    term.buffer.active.cursorY = 4;
    term.data('one\r'); await settle();
    term.buffer.active.cursorY = 8;
    term.data('two\r'); await settle();
    const { result } = h.press(term, { key: 'ArrowUp', ctrlKey: true });
    expect(result).toBe(false);
    expect(term.scrollToLine).toHaveBeenLastCalledWith(4);
    expect(focusedIndex(view)).toBe(2);
  });

  it('Ctrl+Shift+W closes the active pane through the key handler', async () => {
    const view = await openLShape();
    const { result } = h.press(termOf(view, 2), { key: 'W', ctrlKey: true, shiftKey: true });
    await settle();
    expect(result).toBe(false);
    expect(stops()).toEqual(['session-3']);
    expect(regions(view)).toHaveLength(2);
  });

  it('Alt+Shift+= and Alt+Shift+- split the pane from the keyboard', async () => {
    const view = await open();
    expect(h.press(h.terminalFor(view.getByRole('log')), { key: '=', altKey: true, shiftKey: true }).result).toBe(false);
    await settle();
    expect(regions(view)).toHaveLength(2);
    expect(h.press(termOf(view, 1), { key: '-', altKey: true, shiftKey: true }).result).toBe(false);
    await settle();
    expect(regions(view)).toHaveLength(3);
  });
});

describe('visible shortcuts', () => {
  it('split buttons advertise their shortcut in the title', async () => {
    const view = await open();
    expect(view.getByRole('button', { name: 'Split terminal pane right' }).getAttribute('title')).toContain('Split pane right (Alt+Shift+=)');
    expect(view.getByRole('button', { name: 'Split terminal pane down' }).getAttribute('title')).toContain('Split pane down (Alt+Shift+-)');
  });

  it('the actions menu shows shortcut text next to bound pane actions', async () => {
    const view = await open();
    await fireEvent.click(view.getByRole('button', { name: 'Open terminal actions menu' }));
    const menu = within(view.getByRole('menu'));
    expect(menu.getByRole('menuitem', { name: /^Split right/ }).textContent).toContain('Alt+Shift+=');
    expect(menu.getByRole('menuitem', { name: /^Split down/ }).textContent).toContain('Alt+Shift+-');
    expect(menu.getByRole('menuitem', { name: /^Close pane/ }).textContent).toContain('Ctrl+Shift+W');
    expect(menu.getByRole('menuitem', { name: /^Search/ }).textContent).toContain('Ctrl+F');
  });
});

describe('customized keybindings', () => {
  it('a stored override applies at startup and shows in the UI', async () => {
    localStorage.setItem(SHELL_PREFERENCES_STORAGE_KEY, JSON.stringify({ terminalKeybindings: { splitRight: 'Ctrl+Shift+R' } }));
    const view = await open();
    expect(view.getByRole('button', { name: 'Split terminal pane right' }).getAttribute('title')).toContain('Ctrl+Shift+R');
    const term = h.terminalFor(view.getByRole('log'));
    expect(h.press(term, { key: '=', altKey: true, shiftKey: true }).result).toBe(true);
    expect(regions(view)).toHaveLength(1);
    expect(h.press(term, { key: 'r', ctrlKey: true, shiftKey: true }).result).toBe(false);
    await settle();
    expect(regions(view)).toHaveLength(2);
  });

  it('a preference change remaps live: new chord works, old chord stops, labels update', async () => {
    const view = await openLShape();
    rust.seed('preferences', { terminalKeybindings: { focusPaneUp: 'Ctrl+Shift+K' } });
    await settle();
    const c = termOf(view, 2);
    expect(h.press(c, alt('ArrowUp')).result).toBe(true); // old chord is no longer consumed
    await settle();
    expect(focusedIndex(view)).toBe(2);
    expect(h.press(c, { key: 'k', ctrlKey: true, shiftKey: true }).result).toBe(false);
    await settle();
    expect(focusedIndex(view)).toBe(1);
  });

  it('remapping previousCommand to Alt+ArrowUp is impossible while focus-up owns it: the conflicting override is ignored', async () => {
    const view = await openLShape();
    rust.seed('preferences', { terminalKeybindings: { previousCommand: 'Alt+ArrowUp' } });
    await settle();
    h.press(termOf(view, 2), alt('ArrowUp'));
    await settle();
    expect(focusedIndex(view)).toBe(1);
  });

  it('unbinding closePane makes Ctrl+Shift+W pass through to the shell', async () => {
    const view = await openLShape();
    rust.seed('preferences', { terminalKeybindings: { closePane: '' } });
    await settle();
    expect(h.press(termOf(view, 2), { key: 'W', ctrlKey: true, shiftKey: true }).result).toBe(true);
    await settle();
    expect(stops()).toEqual([]);
    expect(regions(view)).toHaveLength(3);
  });
});
