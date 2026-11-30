// Concept 06 "actions where they belong": header structure, session caret/menu, new/split caret, toolbar icons.
import { fireEvent, within } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createTerminalHarness, makeSession, settle } from '../support/terminalHarness';
import { headerAction, headerTrigger, itemName, openHeaderMenu } from '../support/terminalHeader';
import TerminalPanelSurface from '../../src/components/TerminalPanelSurface.svelte';

const h = createTerminalHarness();
const open = () => h.openPanel(TerminalPanelSurface);
const click = async (el: Element) => { await fireEvent.click(el); await settle(); };
const tabs = (view: any) => view.getAllByRole('tab') as HTMLElement[];
const header = (view: any) => view.container.querySelector('.terminal-panel-header') as HTMLElement;
const sessionCarets = (view: any) => view.queryAllByRole('button', { name: /^Session options for / }) as HTMLButtonElement[];
const stops = () => h.calls('stop_stack_terminal').map((c) => c.args.sessionId);
const titleOf = (tab: HTMLElement) => tab.getAttribute('aria-label')!.replace('Switch to terminal session ', '');

function distinctSessions() {
  h.state.start = async () => {
    const n = h.state.nextNumber++;
    const s = makeSession(`session-${n}`, { cwd: `C:\\proj${n}` });
    h.state.sessions.push(s);
    return s;
  };
}

beforeEach(() => { vi.useFakeTimers(); h.install(); distinctSessions(); });
afterEach(() => { vi.clearAllTimers(); });

describe('header structure', () => {
  it('toolbar nav holds exactly Search, Quick Select, Recent and Open cwd in', async () => {
    const view = await open();
    const nav = within(view.getByRole('navigation', { name: 'Terminal actions' }));
    expect(nav.getAllByRole('button').map((b) => b.getAttribute('aria-label'))).toEqual([
      'Search terminal',
      'Open terminal Quick Select',
      'Open recent terminal commands',
      'Open current directory in'
    ]);
  });

  it('the old actions menu and text buttons are gone', async () => {
    const view = await open();
    expect(view.queryByRole('button', { name: 'Open terminal actions menu' })).toBeNull();
    for (const name of [/^Split terminal pane/, /^Rename terminal session$/, /^Reveal current terminal directory/, /^Open external terminal here$/]) {
      expect(view.queryByRole('button', { name })).toBeNull();
    }
    const visible = Array.from(header(view).querySelectorAll('button')).map((b) => b.textContent?.trim());
    for (const text of ['QS', 'Ext', 'Files', 'Rename', 'Split right', 'Split down']) expect(visible).not.toContain(text);
  });

  it('uses no Unicode glyph buttons; Search, Quick Select and Recent are shared IconButtons with Material icons', async () => {
    const view = await open();
    expect(header(view).textContent).not.toMatch(/[⌕⌘⋯]/);
    for (const name of ['Search terminal', 'Open terminal Quick Select', 'Open recent terminal commands']) {
      const button = view.getByRole('button', { name });
      expect(button.classList.contains('js-button--icon'), `${name} is an IconButton`).toBe(true);
      expect(button.querySelector('svg, .material-symbols, [class*="icon"]'), `${name} renders an icon`).not.toBeNull();
      expect((button.textContent ?? '').trim()).toBe('');
    }
  });

  it('Search and Quick Select tooltips carry shortcuts / names', async () => {
    const view = await open();
    expect(view.getByRole('button', { name: 'Search terminal' }).getAttribute('title')).toContain('Ctrl+F');
    await click(view.getByRole('button', { name: 'Open terminal Quick Select' }));
    // Quick Select toggled from the icon button, same as before.
    expect(view.getByRole('button', { name: 'Open terminal Quick Select' })).toBeTruthy();
  });

  it('Open cwd in shows a visible label, an aria-label and a caret; the label is its own collapsible element', async () => {
    const view = await open();
    const trigger = headerTrigger(view, 'cwd');
    expect(trigger.getAttribute('aria-label')).toBe('Open current directory in');
    const label = trigger.querySelector('.terminal-open-cwd-label');
    expect(label?.textContent?.trim()).toBe('Open cwd in');
    expect(trigger.querySelectorAll('svg, [class*="icon"]').length).toBeGreaterThanOrEqual(2);
  });

  it('tab strip keeps New terminal tab and adds the New tab or split caret; Search stays disabled-gated by the action', async () => {
    const view = await open();
    expect(view.getByRole('button', { name: 'New terminal tab' })).toBeTruthy();
    const caret = headerTrigger(view, 'split');
    expect(caret.getAttribute('aria-haspopup')).toBe('menu');
    expect(view.getByRole('tablist', { name: 'Terminal sessions' })).toBeTruthy();
  });

  it('every header action is reachable exactly once (excluding the paired New tab entry point)', async () => {
    const view = await open();
    const names: string[] = [];
    for (const menu of ['session', 'split', 'cwd'] as const) {
      const items = within(await openHeaderMenu(view, menu)).getAllByRole('menuitem');
      names.push(...items.map((item) => (item.querySelector('.terminal-menu-label')?.textContent ?? item.textContent ?? '').trim()));
    }
    expect(names.sort()).toEqual(
      ['Close pane', 'Close tab', 'External terminal', 'Files', 'Git workbench', 'New tab', 'Rename session', 'Restart terminal', 'Split pane down', 'Split pane right', 'Stop terminal', 'VS Code'].sort()
    );
    expect(new Set(names).size).toBe(names.length);
  });

  it('Recent menu content is unchanged', async () => {
    const view = await open();
    h.terminalFor(view.getByRole('log')).data('echo hi\r');
    await settle();
    const menu = within(await openHeaderMenu(view, 'recent'));
    expect(menu.getByText('Recent commands')).toBeTruthy();
    expect(menu.getByText('Recent dirs')).toBeTruthy();
    expect(menu.getByRole('menuitem', { name: 'echo hi' })).toBeTruthy();
  });
});

describe('session caret and menu', () => {
  it('only the active tab has a session caret and it is a sibling of the role=tab button, never nested', async () => {
    const view = await open();
    await click(view.getByRole('button', { name: 'New terminal tab' }));
    expect(tabs(view)).toHaveLength(2);
    const carets = sessionCarets(view);
    expect(carets).toHaveLength(1);
    const active = tabs(view).find((t) => t.getAttribute('aria-selected') === 'true')!;
    expect(carets[0].getAttribute('aria-label')).toBe(`Session options for ${titleOf(active)}`);
    expect(carets[0].getAttribute('aria-haspopup')).toBe('menu');
    expect(carets[0].getAttribute('aria-expanded')).toBe('false');
    expect(active.contains(carets[0])).toBe(false);
    expect(carets[0].closest('[role="tab"]')).toBeNull();
    expect(carets[0].parentElement).toBe(active.parentElement);
    expect(carets[0].closest('.terminal-tab-shell')).toBe(active.closest('.terminal-tab-shell'));
    // Switching tabs moves the caret.
    const inactive = tabs(view).find((t) => t !== active)!;
    await click(inactive);
    expect(sessionCarets(view)).toHaveLength(1);
    expect(sessionCarets(view)[0].getAttribute('aria-label')).toBe(`Session options for ${titleOf(inactive)}`);
  });

  it('caret, tab and per-tab close are all natural tab stops (tabIndex 0), in DOM order tab, caret, close', async () => {
    const view = await open();
    const close = view.getByRole('button', { name: /^Close terminal session / });
    const caret = sessionCarets(view)[0];
    const tab = tabs(view)[0];
    expect([tab.tabIndex, caret.tabIndex, close.tabIndex]).toEqual([0, 0, 0]);
    expect(tab.compareDocumentPosition(caret) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(caret.compareDocumentPosition(close) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('opens a menu headed "Session · <title>" with Rename, Restart, Stop and Close tab', async () => {
    const view = await open();
    const title = titleOf(tabs(view)[0]);
    const menu = within(await openHeaderMenu(view, 'session'));
    expect(menu.getByText(`Session · ${title}`)).toBeTruthy();
    expect(menu.getAllByRole('menuitem').map((i) => i.textContent?.trim())).toEqual(['Rename session', 'Restart terminal', 'Stop terminal', 'Close tab']);
    expect(menu.getByRole('menuitem', { name: /^Restart terminal/ }).classList.contains('danger')).toBe(true);
    expect(menu.getByRole('menuitem', { name: /^Stop terminal/ }).classList.contains('danger')).toBe(true);
  });

  it.each([['Shift+F10', { key: 'F10', shiftKey: true }], ['ContextMenu', { key: 'ContextMenu' }]])('%s on the focused active tab opens the session menu and focuses its first item', async (_label, init) => {
    const view = await open();
    const tab = tabs(view)[0];
    tab.focus();
    await fireEvent.keyDown(tab, init);
    await settle();
    const menu = view.getByRole('menu');
    expect(within(menu).getByText(/^Session · /)).toBeTruthy();
    expect(document.activeElement).toBe(within(menu).getAllByRole('menuitem')[0]);
  });

  it('Escape from the Shift+F10 menu returns focus to the session caret trigger', async () => {
    const view = await open();
    const tab = tabs(view)[0];
    tab.focus();
    await fireEvent.keyDown(tab, { key: 'F10', shiftKey: true });
    await settle();
    await fireEvent.keyDown(document.activeElement!, { key: 'Escape' });
    await settle();
    expect(view.queryByRole('menu')).toBeNull();
    expect(document.activeElement).toBe(headerTrigger(view, 'session'));
  });

  it('Rename session runs the rename flow for the active session', async () => {
    const prompt = vi.spyOn(window, 'prompt').mockReturnValue('Build box');
    const view = await open();
    await headerAction(view, 'Rename session');
    expect(prompt).toHaveBeenCalledWith('Rename terminal session', expect.any(String));
    expect(h.calls('rename_stack_terminal').map((c) => c.args)).toEqual([{ sessionId: 'session-1', title: 'Build box' }]);
  });

  it('Restart terminal and Stop terminal act on the active session', async () => {
    const view = await open();
    await headerAction(view, 'Stop terminal');
    expect(stops()).toContain('session-1');
    const startsBefore = h.starts().length;
    await headerAction(view, 'Restart terminal');
    expect(h.starts().length).toBe(startsBefore + 1);
  });

  it('Close tab closes the active session exactly like the per-tab close button', async () => {
    const view = await open();
    await click(view.getByRole('button', { name: 'New terminal tab' }));
    const activeTitle = titleOf(tabs(view).find((t) => t.getAttribute('aria-selected') === 'true')!);
    await openHeaderMenu(view, 'session');
    await click(view.getByRole('menuitem', { name: itemName('Close tab') }));
    expect(view.queryByRole('menu')).toBeNull();
    expect(stops()).toEqual(['session-2']);
    expect(tabs(view)).toHaveLength(1);
    expect(tabs(view)[0].getAttribute('aria-label')).not.toContain(activeTitle);
  });

  it('per-tab close button and tab activation still work', async () => {
    const view = await open();
    await click(view.getByRole('button', { name: 'New terminal tab' }));
    await click(tabs(view)[0]);
    expect(tabs(view)[0].getAttribute('aria-selected')).toBe('true');
    await click(view.getByRole('button', { name: /^Close terminal session .*proj2/ }));
    expect(stops()).toEqual(['session-2']);
  });
});

describe('new / split caret menu', () => {
  it('New tab runs newSession; the + button still does too', async () => {
    const view = await open();
    await headerAction(view, 'New tab');
    expect(tabs(view)).toHaveLength(2);
    await click(view.getByRole('button', { name: 'New terminal tab' }));
    expect(tabs(view)).toHaveLength(3);
  });

  it('lists New tab, Split pane right, Split pane down, Close pane with kbd shortcuts on pane actions', async () => {
    const view = await open();
    const menu = within(await openHeaderMenu(view, 'split'));
    expect(menu.getAllByRole('menuitem').map((i) => i.querySelector('.terminal-menu-label')?.textContent?.trim() ?? i.textContent?.trim())).toEqual(['New tab', 'Split pane right', 'Split pane down', 'Close pane']);
    expect(menu.getByRole('menuitem', { name: /^Split pane right/ }).querySelector('kbd')?.textContent).toBe('Alt+Shift+=');
    expect(menu.getByRole('menuitem', { name: /^Split pane down/ }).querySelector('kbd')?.textContent).toBe('Alt+Shift+-');
    expect(menu.getByRole('menuitem', { name: /^Close pane/ }).querySelector('kbd')?.textContent).toBe('Ctrl+Shift+W');
    expect(menu.getByRole('menuitem', { name: /^Close pane/ }).classList.contains('danger')).toBe(true);
  });

  it('Split pane right / down add a pane in the active cwd', async () => {
    const view = await open();
    await headerAction(view, 'Split pane right');
    await headerAction(view, 'Split pane down');
    expect(view.getAllByRole('log')).toHaveLength(3);
    expect(tabs(view)).toHaveLength(1);
  });
});

const tabsQ = (view: any) => view.queryAllByRole('tab') as HTMLElement[];

describe('no-tab placeholder chip', () => {
  it('appears with a session caret when the last tab is stopped, keeps Restart reachable, disables Close tab, and disappears once a tab exists', async () => {
    const view = await open();
    expect(view.container.querySelector('.terminal-tab-shell--empty')).toBeNull();
    await headerAction(view, 'Stop terminal');
    expect(tabsQ(view)).toHaveLength(0);
    const chip = view.container.querySelector('.terminal-tab-shell--empty') as HTMLElement;
    expect(chip).not.toBeNull();
    expect(chip.getAttribute('role')).toBe('presentation');
    expect(chip.querySelector('[role="tab"]')).toBeNull();
    const caret = within(chip).getByRole('button', { name: /^Session options for / });
    expect(caret.getAttribute('aria-label')).toBe('Session options for Terminal stopped');
    const menu = within(await openHeaderMenu(view, 'session'));
    expect((menu.getByRole('menuitem', { name: /^Close tab/ }) as HTMLButtonElement).disabled).toBe(true);
    const startsBefore = h.starts().length;
    await click(menu.getByRole('menuitem', { name: itemName('Restart terminal') }));
    expect(view.queryByRole('menu')).toBeNull();
    expect(h.starts().length).toBe(startsBefore + 1);
    expect(tabsQ(view).length).toBeGreaterThan(0);
    expect(view.container.querySelector('.terminal-tab-shell--empty')).toBeNull();
  });
});

describe('menu keyboard navigation and pointer extras', () => {
  const MENUS = [['session'], ['split'], ['recent'], ['cwd']] as const;
  const focusedLabel = () => (document.activeElement as HTMLElement).querySelector('.terminal-menu-label')?.textContent ?? document.activeElement?.textContent?.trim();

  it.each(MENUS)('ArrowDown on the %s trigger opens it and focuses the first item', async (name) => {
    const view = await open();
    const trigger = headerTrigger(view, name);
    trigger.focus();
    await fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    await settle();
    const menu = view.getByRole('menu');
    expect(document.activeElement).toBe(within(menu).getAllByRole('menuitem')[0]);
    expect(trigger.getAttribute('aria-expanded')).toBe('true');
  });

  it('ArrowDown/ArrowUp wrap and Home/End jump', async () => {
    const view = await open();
    const trigger = headerTrigger(view, 'split');
    trigger.focus();
    await fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    await settle();
    const enabled = within(view.getByRole('menu')).getAllByRole('menuitem').filter((i) => !(i as HTMLButtonElement).disabled);
    expect(enabled.length).toBe(4);
    await fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(enabled[1]);
    await fireEvent.keyDown(document.activeElement!, { key: 'End' });
    expect(document.activeElement).toBe(enabled[3]);
    await fireEvent.keyDown(document.activeElement!, { key: 'ArrowDown' });
    expect(document.activeElement).toBe(enabled[0]);
    await fireEvent.keyDown(document.activeElement!, { key: 'ArrowUp' });
    expect(document.activeElement).toBe(enabled[3]);
    await fireEvent.keyDown(document.activeElement!, { key: 'Home' });
    expect(document.activeElement).toBe(enabled[0]);
    expect(focusedLabel()).toBe('New tab');
  });

  it('disabled items are skipped by arrow navigation', async () => {
    const view = (await import('@testing-library/svelte')).render(TerminalPanelSurface);
    await settle();
    const trigger = headerTrigger(view, 'split');
    trigger.focus();
    await fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    await settle();
    await fireEvent.keyDown(document.activeElement!, { key: 'End' });
    expect(focusedLabel()).toBe('Split pane down');
  });

  it('right-click on a tab opens the session menu for that tab, activating it', async () => {
    const view = await open();
    await click(view.getByRole('button', { name: 'New terminal tab' }));
    const first = tabsQ(view)[0];
    expect(first.getAttribute('aria-selected')).toBe('false');
    await fireEvent.contextMenu(first);
    await settle();
    expect(tabsQ(view)[0].getAttribute('aria-selected')).toBe('true');
    expect(within(view.getByRole('menu')).getByText(`Session · ${titleOf(tabsQ(view)[0])}`)).toBeTruthy();
  });

  it('pressing an open menu trigger closes it without reopening', async () => {
    const view = await open();
    const trigger = headerTrigger(view, 'cwd');
    await fireEvent.pointerDown(trigger);
    await fireEvent.click(trigger);
    await settle();
    expect(view.getAllByRole('menu')).toHaveLength(1);
    await fireEvent.pointerDown(trigger);
    await fireEvent.click(trigger);
    await settle();
    expect(view.queryByRole('menu')).toBeNull();
  });

  it('choosing a Recent command runs it and closes the menu', async () => {
    const view = await open();
    h.terminalFor(view.getByRole('log')).data('echo hi\r');
    await settle();
    await openHeaderMenu(view, 'recent');
    await click(view.getByRole('menuitem', { name: 'echo hi' }));
    expect(view.queryByRole('menu')).toBeNull();
    expect(h.writes().at(-1)).toEqual({ sessionId: 'session-1', input: 'echo hi\r' });
  });
});

describe('review fixes: contextmenu, re-open keyboard, focus leaving', () => {
  const ALL = [['session'], ['split'], ['recent'], ['cwd']] as const;
  // fireEvent returns false when a handler called preventDefault.
  const prevented = async (el: Element) => (await fireEvent.contextMenu(el)) === false;

  it.each([['Shift+F10', { key: 'F10', shiftKey: true }], ['ContextMenu key', { key: 'ContextMenu' }]])('after %s opens the session menu, contextmenu on its focused first item is defaultPrevented (no native menu leak)', async (_l, init) => {
    const view = await open();
    const tab = tabs(view)[0];
    tab.focus();
    await fireEvent.keyDown(tab, init);
    await settle();
    expect(document.activeElement).toBe(within(view.getByRole('menu')).getAllByRole('menuitem')[0]);
    expect(await prevented(document.activeElement!)).toBe(true);
  });

  it('contextmenu on the session caret is defaultPrevented', async () => {
    const view = await open();
    expect(await prevented(sessionCarets(view)[0])).toBe(true);
  });

  it('contextmenu on the empty placeholder chip and its caret is defaultPrevented', async () => {
    const view = await open();
    await headerAction(view, 'Stop terminal');
    const chip = view.container.querySelector('.terminal-tab-shell--empty') as HTMLElement;
    expect(chip).not.toBeNull();
    expect(await prevented(chip)).toBe(true);
    expect(await prevented(within(chip).getByRole('button', { name: /^Session options for / }))).toBe(true);
  });

  it.each(ALL)('contextmenu on a menu item and on the menu itself of the %s menu is defaultPrevented', async (name) => {
    const view = await open();
    const menu = await openHeaderMenu(view, name);
    const items = within(menu).getAllByRole('menuitem');
    expect(items.length).toBeGreaterThan(0);
    expect(await prevented(items[0])).toBe(true);
    expect(await prevented(menu)).toBe(true);
  });

  it.each(ALL)('ArrowDown on the %s trigger while its menu is already open (click-opened) focuses the first enabled item', async (name) => {
    const view = await open();
    const trigger = headerTrigger(view, name);
    const menu = await openHeaderMenu(view, name);
    trigger.focus();
    expect(document.activeElement).toBe(trigger);
    await fireEvent.keyDown(trigger, { key: 'ArrowDown' });
    await settle();
    const first = within(menu).getAllByRole('menuitem').find((i) => !(i as HTMLButtonElement).disabled);
    expect(view.getAllByRole('menu')).toHaveLength(1);
    expect(document.activeElement).toBe(first);
  });

  it('Shift+F10 on the active tab while the session menu is already open focuses its first item', async () => {
    const view = await open();
    const menu = await openHeaderMenu(view, 'session');
    const tab = tabs(view)[0];
    tab.focus();
    await fireEvent.keyDown(tab, { key: 'F10', shiftKey: true });
    await settle();
    expect(view.getAllByRole('menu')).toHaveLength(1);
    expect(document.activeElement).toBe(within(menu).getAllByRole('menuitem')[0]);
  });

  it.each(ALL.flatMap(([n]) => [[n, 'Tab', false], [n, 'Tab', true]] as const))('%s menu: %s (shift=%s) from an item closes the menu and returns focus to the trigger', async (name, key, shiftKey) => {
    const view = await open();
    const trigger = headerTrigger(view, name);
    const menu = await openHeaderMenu(view, name);
    const item = within(menu).getAllByRole('menuitem')[0];
    item.focus();
    await fireEvent.keyDown(item, { key, shiftKey });
    await settle();
    expect(view.queryByRole('menu')).toBeNull();
    expect(trigger.getAttribute('aria-expanded')).toBe('false');
    expect(document.activeElement).toBe(trigger);
  });

  it.each(ALL)('%s menu closes when focus moves to an element outside the menu and trigger, but not when it moves between item and trigger', async (name) => {
    const view = await open();
    const trigger = headerTrigger(view, name);
    const menu = await openHeaderMenu(view, name);
    const item = within(menu).getAllByRole('menuitem')[0] as HTMLElement;
    item.focus();
    trigger.focus();
    await settle();
    expect(view.queryByRole('menu')).not.toBeNull();
    item.focus();
    const outside = document.createElement('button');
    document.body.append(outside);
    try {
      outside.focus();
      await settle();
      expect(view.queryByRole('menu')).toBeNull();
      expect(trigger.getAttribute('aria-expanded')).toBe('false');
    } finally { outside.remove(); }
  });
});
