// Shared helpers for the concept-06 terminal header: four header menus, each opened by a named trigger.
import { fireEvent } from '@testing-library/svelte';
import { tick } from 'svelte';

// Local copy: importing terminalHarness would register its xterm/tauri mocks in suites that bring their own.
async function settle() { for (let i = 0; i < 40; i += 1) { await Promise.resolve(); await tick(); } }

export type HeaderMenu = 'session' | 'split' | 'recent' | 'cwd';

/** Accessible names of the header menu triggers (spec: concept-06 target layout). */
export const HEADER_TRIGGERS: Record<HeaderMenu, string | RegExp> = {
  session: /^Session options for /,
  split: 'New tab or split',
  recent: 'Open recent terminal commands',
  cwd: 'Open current directory in'
};

/** Which header menu owns each action's menu item. */
export const MENU_OF_ITEM: Record<string, HeaderMenu> = {
  'Rename session': 'session',
  'Restart terminal': 'session',
  'Stop terminal': 'session',
  'Close tab': 'session',
  'New tab': 'split',
  'Split pane right': 'split',
  'Split pane down': 'split',
  'Close pane': 'split',
  Files: 'cwd',
  'External terminal': 'cwd',
  'VS Code': 'cwd',
  'Git workbench': 'cwd'
};

export const headerTrigger = (view: any, menu: HeaderMenu) => view.getByRole('button', { name: HEADER_TRIGGERS[menu] }) as HTMLButtonElement;
export const itemName = (name: string) => new RegExp(`^${name.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(\\s|$)`);

export async function openHeaderMenu(view: any, menu: HeaderMenu) {
  await fireEvent.click(headerTrigger(view, menu));
  await settle();
  return view.getByRole('menu') as HTMLElement;
}

/** Open the owning header menu and choose the item; returns after the action settles. */
export async function headerAction(view: any, name: string) {
  await openHeaderMenu(view, MENU_OF_ITEM[name]);
  await fireEvent.click(view.getByRole('menuitem', { name: itemName(name) }));
  await settle();
}
