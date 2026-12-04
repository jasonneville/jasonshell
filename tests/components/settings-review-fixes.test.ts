// Review findings A1-A6 (frame / ThemeEditor) and B1-B4 (shortcuts, power, drawer). RED first: each test names its finding.
import { fireEvent, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { SETTINGS_REGISTRY, settingsBreadcrumb } from '../../src/features/settings/settingsRegistry';
import { buildShortcutRows, type ShortcutRowInput } from '../../src/features/settings/shortcuts/shortcutRows';
import { DEFAULT_TERMINAL_KEYBINDINGS } from '../../src/features/terminal/terminalKeybindings';
import { defaultShellSettings, defaultStandardHotkeySettings } from '../../src/lib/settings';
import { setUiStateNotice } from '../../src/lib/uiState';
import { installSettingsIpc, mountSettings, pageName, type PageHarness } from '../support/settingsPageHarness';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let h: PageHarness;
let handlers: Map<string, ((event: { payload: unknown }) => void)[]>;
const send = (name: string, payload: unknown = {}) => { for (const handler of handlers.get(name) ?? []) handler({ payload }); };

/** Installs the IPC stand-in and records every native event listener so a test can emit `surface:shown`. */
function install(configure?: (harness: PageHarness) => void, options?: { uiState?: boolean }) {
  localStorage.clear();
  h = installSettingsIpc(configure, options);
  handlers = new Map();
  tauriMocks().listen.mockImplementation(async (name: string, handler: (event: { payload: unknown }) => void) => {
    handlers.set(name, [...(handlers.get(name) ?? []), handler]);
    return vi.fn();
  });
  // The enter animation runs on a show; jsdom has no Web Animations.
  (HTMLElement.prototype as any).animate = () => ({ finished: Promise.resolve(), cancel() {}, finish() {} });
  return h;
}
beforeEach(() => { install(); });

const searchBox = (view: { getByRole: any }) => view.getByRole('searchbox', { name: 'Search settings' }) as HTMLInputElement;
const calls = (name: string) => tauriMocks().invoke.mock.calls.filter(([command]) => command === name);
const hides = () => calls('hide_settings_panel');

describe('A: frame review findings', () => {
  it('A1 hide then show clears the query and focuses Search settings', async () => {
    const { view, navButton } = await (async () => { const m = await mountSettings(h); return { ...m, navButton: (l: string) => within(m.nav).getByRole('button', { name: pageName(l) }) }; })();
    const user = userEvent.setup();
    await user.type(searchBox(view), 'clipboard');
    navButton('Shortcuts').focus();
    expect(searchBox(view).value).toBe('clipboard');
    await waitFor(() => expect(handlers.get('surface:shown')?.length ?? 0).toBeGreaterThan(0));
    send('surface:shown');
    await waitFor(() => expect(searchBox(view).value).toBe(''));
    expect(document.activeElement).toBe(searchBox(view));
  });

  it('A2 jumping to a row with no focusable descendant focuses the row and closes the results sheet', async () => {
    install((harness) => { harness.updater = { state: 'disabled', currentVersion: '0.1.0', reason: 'devBuild' as any, message: 'Updates are off.' }; });
    const { view, go, page } = await mountSettings(h);
    const entry = SETTINGS_REGISTRY.find((item) => item.id === 'updates-power.updates')!;
    const user = userEvent.setup();
    await user.type(searchBox(view), 'updates');
    const list = await view.findByRole('listbox', { name: 'Settings results' });
    const option = within(list).getAllByRole('option').find((candidate) => candidate.textContent?.includes(settingsBreadcrumb(entry)))!;
    await fireEvent.click(option);
    const row = view.container.querySelector(`[data-setting-id="${entry.id}"]`) as HTMLElement;
    await waitFor(() => expect(row.getAttribute('data-highlighted')).toBe('true'));
    expect(page('updates-power').hasAttribute('hidden')).toBe(false);
    expect(row.querySelector('button:not([disabled]), input:not([disabled])'), 'precondition: no enabled control inside the row').toBeNull();
    await waitFor(() => expect(document.activeElement).toBe(row));
    expect(row.getAttribute('tabindex')).toBe('-1');
    expect(view.queryByRole('listbox', { name: 'Settings results' })).toBeNull();
    void go;
  });

  it('A3 Tab from the field enters the open sheet (browse tile, then option) and Shift+Tab returns to the field', async () => {
    const { view, nav } = await mountSettings(h);
    const user = userEvent.setup();
    const field = searchBox(view);
    field.focus();
    const inSheet = (el: Element | null) => !!el && !nav.contains(el) && !el.closest('section[data-settings-page]') && !el.closest('header') && el !== field;

    await user.tab();
    const tile = document.activeElement as HTMLElement;
    expect(inSheet(tile), `focus should be on a browse tile, was ${tile?.outerHTML?.slice(0, 80)}`).toBe(true);
    expect(tile.tagName).toBe('BUTTON');
    expect(pageNameFor(tile)).toBeTruthy();
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(field);

    await user.type(field, 'clipboard');
    const list = await view.findByRole('listbox', { name: 'Settings results' });
    await user.tab();
    expect(list.contains(document.activeElement), 'focus moves into the results listbox').toBe(true);
    expect(view.queryByRole('listbox', { name: 'Settings results' })).toBeTruthy();
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(field);
    expect(view.queryByRole('listbox', { name: 'Settings results' })).toBeTruthy();
  });

  it('A5 Escape with focus inside the sheet clears the query and returns focus to the field', async () => {
    const { view } = await mountSettings(h);
    const user = userEvent.setup();
    await user.type(searchBox(view), 'clipboard');
    const list = await view.findByRole('listbox', { name: 'Settings results' });
    await user.tab();
    const focused = document.activeElement as HTMLElement;
    expect(list.contains(focused)).toBe(true);
    await fireEvent.keyDown(focused, { key: 'Escape' });
    expect(searchBox(view).value).toBe('');
    expect(document.activeElement).toBe(searchBox(view));
    expect(hides()).toHaveLength(0);
  });

  it('A4 the Appearance sidebar button carries a notice badge when ThemeEditor has a notice while Appearance is hidden', async () => {
    const { nav, go } = await mountSettings(h);
    try {
      await go('Bars & clock');
      const appearance = () => within(nav).getByRole('button', { name: /^Appearance/ });
      expect(appearance().textContent).not.toMatch(/notice/i);
      setUiStateNotice('Saved themes were migrated.');
      await waitFor(() => expect(within(nav).getByRole('button', { name: /^Appearance.*notice/i })).toBeTruthy());
    } finally { setUiStateNotice(null); }
  });

  it('A6 resolving the discard prompt after leaving Appearance never drops focus on the body', async () => {
    install(undefined, { uiState: true });
    const { view, nav, go } = await mountSettings(h);
    await fireEvent.click(view.getByRole('button', { name: 'Create copy' }));
    await fireEvent.input(await view.findByRole('textbox', { name: 'Theme name' }), { target: { value: 'Unsaved' } });
    await fireEvent.click(within(view.getByRole('radiogroup', { name: 'Themes' })).getByRole('radio', { name: /^Base Light/ }));
    const prompt = await view.findByRole('alertdialog');
    await go('Bars & clock');
    await fireEvent.click(within(prompt).getByRole('button', { name: 'Keep editing' }));
    await waitFor(() => expect(view.queryByRole('alertdialog')).toBeNull());
    const active = document.activeElement as HTMLElement;
    expect(active).not.toBe(document.body);
    expect(active.closest('[hidden]'), 'focus must be on a visible element').toBeNull();
    expect(nav.isConnected).toBe(true);
  });
});

function pageNameFor(tile: HTMLElement) {
  const text = (tile.getAttribute('aria-label') ?? tile.textContent ?? '').trim();
  return ['Get started', 'Appearance', 'Bars & clock', 'Shortcuts', 'Speech', 'Search', 'Automation', 'Updates & power', 'Advanced'].some((label) => text.startsWith(label));
}

describe('B1 shortcut row model: terminal-only reserved chords', () => {
  const base = (): ShortcutRowInput => ({
    draft: defaultStandardHotkeySettings(), saved: defaultStandardHotkeySettings(), customDraft: [], savedCustom: [],
    terminal: { ...DEFAULT_TERMINAL_KEYBINDINGS }, targets: null, inactiveGlobal: new Map(), inactiveCustom: () => ''
  });
  const status = (rows: ReturnType<typeof buildShortcutRows>, uid: string) => rows.find((row) => row.uid === uid)!.status;

  it('a global row on Ctrl+F or Ctrl+Shift+C is not Reserved', () => {
    for (const chord of ['Ctrl+F', 'Ctrl+Shift+C']) {
      const input = base();
      input.draft = { ...input.draft, search: chord } as any;
      expect(status(buildShortcutRows(input), 'global:search'), chord).toBe('active');
    }
  });

  it('a custom row on Ctrl+F is not Reserved', () => {
    const input = base();
    input.customDraft = [{ id: 'c1', binding: 'Ctrl+F', action: 'setMute', target: 'toggle' } as any];
    expect(status(buildShortcutRows(input), 'custom:c1')).toBe('active');
  });

  it('Windows-reserved chords stay Reserved for global rows, and terminal rows keep terminal reserved chords', () => {
    const globalInput = base();
    globalInput.draft = { ...globalInput.draft, search: 'Alt+Space' } as any;
    expect(status(buildShortcutRows(globalInput), 'global:search')).toBe('reserved');
    const zInput = base();
    zInput.draft = { ...zInput.draft, search: 'Ctrl+Z' } as any;
    expect(status(buildShortcutRows(zInput), 'global:search')).toBe('reserved');
    const terminalInput = base();
    terminalInput.terminal = { ...terminalInput.terminal, splitRight: 'Ctrl+F' };
    expect(status(buildShortcutRows(terminalInput), 'terminal:splitRight')).toBe('reserved');
  });
});

describe('B2 Keyboard map conflicts ignore the scope filter', () => {
  it('a cross-scope duplicate stays data-conflict on the map key in a single-scope view', async () => {
    install((harness) => {
      harness.committed = defaultShellSettings();
      harness.committed.customHotkeys = [{ id: 'c1', binding: 'Alt+O', action: 'toggleTerminal', target: null }] as any;
    });
    const { view, go, page } = await mountSettings(h);
    await go('Shortcuts');
    const shortcuts = page('shortcuts');
    await waitFor(() => expect((within(shortcuts).getByRole('button', { name: 'Capture Search shortcut' }) as HTMLButtonElement).disabled).toBe(false));
    const key = () => within(within(shortcuts).getByRole('group', { name: 'Keyboard map' })).getAllByRole('button').find((button) => /^O(?!\w)/.test(button.getAttribute('aria-label') ?? button.textContent!.trim()))!;
    expect(key().getAttribute('data-conflict')).toBe('true');
    await fireEvent.click(within(within(shortcuts).getByRole('radiogroup', { name: 'Shortcut scope' })).getByRole('radio', { name: /^Custom/ }));
    expect(key().getAttribute('data-conflict'), 'conflict is computed over all rows, not the filtered scope').toBe('true');
    void view;
  });
});

describe('B3 power confirmation Escape', () => {
  it('Escape inside a pending power confirmation cancels it without a native call and keeps the panel open', async () => {
    const { view, go, hides: panelHides } = await mountSettings(h);
    await go('Updates & power');
    await fireEvent.click(view.getByRole('button', { name: 'Restart' }));
    const dialog = await view.findByRole('alertdialog', { name: 'Confirm Restart' });
    const cancel = within(dialog).getByRole('button', { name: 'Cancel' });
    cancel.focus();
    await fireEvent.keyDown(cancel, { key: 'Escape' });
    await waitFor(() => expect(view.queryByRole('alertdialog', { name: 'Confirm Restart' })).toBeNull());
    expect(calls('trigger_system_power_action')).toHaveLength(0);
    expect(panelHides()).toHaveLength(0);
  });
});

describe('B4 plugin drawer focus containment', () => {
  it('focus moving outside the open drawer is pulled back into the dialog', async () => {
    install((harness) => {
      harness.plugins = { plugins: [{ id: 'my-links', name: 'My links', description: 'Links', entryCount: 4, enabled: false, errors: [] }], loadErrors: [] };
    });
    const { view, go, page, nav } = await mountSettings(h);
    await go('Search');
    const trigger = await within(page('search')).findByRole('button', { name: 'Details for My links' });
    trigger.focus();
    await fireEvent.click(trigger);
    const dialog = await view.findByRole('dialog', { name: 'My links' });
    await waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
    within(nav).getByRole('button', { name: /^Appearance/ }).focus();
    await waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
    searchBox(view).focus();
    await waitFor(() => expect(dialog.contains(document.activeElement)).toBe(true));
  });
});
