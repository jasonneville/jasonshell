// Settings overhaul wave 1: the sidebar frame, page switching, registry-backed search and keyboard rules.
// Contract: docs/plans/settings-overhaul-contract.md sections 2 and 3. Production-mounted Settings; only the native
// boundary (Tauri IPC + the Rust-owned state feed) is replaced.
import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { SETTINGS_PAGES } from '../../src/features/settings/settingsPages';
import { SETTINGS_REGISTRY, searchSettings, settingsBreadcrumb } from '../../src/features/settings/settingsRegistry';
import { defaultShellSettings } from '../../src/lib/settings';
import { createSettingsFeed } from '../support/settingsFeed';
import type { FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: (name: string, handler: unknown) => tauriMocks().listen(name, handler, { target: { kind: 'WebviewWindow', label: 'settings-panel' } }) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

const actions = ['search', 'terminal', 'stackBrowser', 'speechTranscription', 'snipping', 'processManager', 'settings', 'quickCommands'];
let committed: ReturnType<typeof defaultShellSettings>;
let feed: FakeStateFeed;
let saves: any[];
let leaseCounter: number;
let runtimeRevision: number;

beforeEach(() => {
  localStorage.clear();
  committed = defaultShellSettings();
  saves = [];
  leaseCounter = 0;
  runtimeRevision = 1;
  feed = createSettingsFeed();
  feed.project('settings', () => structuredClone(committed));
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  // jsdom has no scrollIntoView; the frame scrolls the found row into view.
  if (!Element.prototype.scrollIntoView) Element.prototype.scrollIntoView = () => undefined;
  tauriMocks().listen.mockResolvedValue(vi.fn());
  tauriMocks().invoke.mockImplementation(feed.wrap(async (command: string, args?: any) => {
    if (command === 'get_standard_hotkey_status') {
      return { revision: runtimeRevision, bindings: actions.map((action, index) => ({ action, id: index + 1, binding: (committed.hotkeys as any)[action], active: true, reason: null, state: 'active' })) };
    }
    if (command === 'begin_standard_hotkey_capture') {
      return { leaseId: `lease-${++leaseCounter}`, revision: Number(args?.request?.revision), sequence: 0, expiresInMs: 2000, registeredBindings: Object.values(committed.hotkeys) };
    }
    if (command === 'renew_standard_hotkey_capture') return { leaseId: `lease-${leaseCounter}`, revision: runtimeRevision, sequence: 0, expiresInMs: 2000, registeredBindings: [] };
    if (command === 'end_standard_hotkey_capture') return null;
    if (command === 'get_backdrop_status') return { active: 'opaque', reason: 'osUnsupported' };
    if (command === 'list_search_plugins') return { plugins: [], loadErrors: [] };
    if (command === 'save_shell_settings') {
      committed = structuredClone(args?.settings);
      saves.push(structuredClone(committed));
      feed.publish('settings', null);
      return structuredClone(committed);
    }
    if (command === 'hide_settings_panel') return null;
    return null;
  }, 'settings-panel'));
});

const escapeRegExp = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
const pageNamePattern = (label: string) => new RegExp(`^${escapeRegExp(label)}(?![\\w&])`);

async function mount() {
  const view = render(SettingsPanelSurface);
  await waitFor(() => expect(feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  const nav = view.getByRole('navigation', { name: 'Settings sections' });
  const navButton = (label: string) => within(nav).getByRole('button', { name: pageNamePattern(label) });
  const page = (id: string) => view.container.querySelector(`section[data-settings-page="${id}"]`) as HTMLElement;
  const search = () => view.getByRole('searchbox', { name: 'Search settings' }) as HTMLInputElement;
  // Wait until the loaded settings enable the Search page controls (they live in a hidden page: opt in to hidden nodes).
  await waitFor(() => expect(within(page('search')).getByRole('switch', { name: 'Clipboard history', hidden: true }).hasAttribute('disabled')).toBe(false));
  return { view, nav, navButton, page, search };
}

const hides = () => tauriMocks().invoke.mock.calls.filter(([command]) => command === 'hide_settings_panel');
const calls = (name: string) => tauriMocks().invoke.mock.calls.filter(([command]) => command === name);

describe('Settings frame: sidebar, pages and chrome', () => {
  it('renders the Settings sections nav with the nine page buttons in order and Appearance current', async () => {
    const { nav, navButton } = await mount();
    const labels = SETTINGS_PAGES.map((page) => page.label);
    expect(labels).toEqual(['Get started', 'Appearance', 'Bars & clock', 'Shortcuts', 'Speech', 'Search', 'Automation', 'Updates & power', 'Advanced']);
    const buttons = labels.map((label) => navButton(label));
    const order = within(nav).getAllByRole('button');
    const indexes = buttons.map((button) => order.indexOf(button));
    expect(indexes.every((index) => index >= 0)).toBe(true);
    expect([...indexes].sort((a, b) => a - b)).toEqual(indexes);
    expect(buttons.map((button) => button.getAttribute('aria-current'))).toEqual([null, 'page', null, null, null, null, null, null, null]);
    for (const heading of ['Personalize', 'Input', 'Search & automation', 'System']) expect(within(nav).getByText(heading)).toBeTruthy();
  });

  it('switches pages with hidden, keeps every page mounted and moves aria-current', async () => {
    const { view, navButton, page } = await mount();
    const ids = SETTINGS_PAGES.map((p) => p.id);
    expect(view.container.querySelectorAll('section[data-settings-page]')).toHaveLength(9);
    for (const id of ids) expect(page(id), id).toBeTruthy();
    expect(page('appearance').hasAttribute('hidden')).toBe(false);
    for (const id of ids.filter((id) => id !== 'appearance')) expect(page(id).hasAttribute('hidden'), id).toBe(true);

    await fireEvent.click(navButton('Shortcuts'));
    expect(navButton('Shortcuts').getAttribute('aria-current')).toBe('page');
    expect(navButton('Appearance').getAttribute('aria-current')).toBeNull();
    expect(page('shortcuts').hasAttribute('hidden')).toBe(false);
    expect(page('appearance').hasAttribute('hidden')).toBe(true);
    expect(view.container.querySelectorAll('section[data-settings-page]')).toHaveLength(9);
    expect(within(page('shortcuts')).getByRole('heading', { level: 2, name: 'Shortcuts' })).toBeTruthy();

    await fireEvent.click(navButton('Appearance'));
    expect(page('appearance').hasAttribute('hidden')).toBe(false);
    expect(page('shortcuts').hasAttribute('hidden')).toBe(true);
  });

  it('renders every registry id as a data-setting-id element, hidden pages included', async () => {
    const { view } = await mount();
    const missing = SETTINGS_REGISTRY.filter((entry) => !view.container.querySelector(`[data-setting-id="${entry.id}"]`)).map((entry) => entry.id);
    expect(missing).toEqual([]);
    for (const entry of SETTINGS_REGISTRY) {
      const row = view.container.querySelector(`[data-setting-id="${entry.id}"]`)!;
      expect(row.closest('section[data-settings-page]')?.getAttribute('data-settings-page'), entry.id).toBe(entry.page);
    }
  });

  it('has no Done button, keeps Reset presentation in Appearance and Exit JasonShell in the nav footer', async () => {
    const { view, nav, page } = await mount();
    expect(view.queryByRole('button', { name: 'Done', hidden: true })).toBeNull();
    expect(view.queryByRole('button', { name: 'Reset', hidden: true })).toBeNull();
    expect(within(page('appearance')).getByRole('button', { name: 'Reset presentation' })).toBeTruthy();
    expect(view.getAllByRole('button', { name: 'Reset presentation', hidden: true })).toHaveLength(1);
    expect(within(nav).getByRole('button', { name: 'Exit JasonShell' })).toBeTruthy();
    expect(view.getByRole('button', { name: 'Close settings' })).toBeTruthy();
    expect(view.getByRole('heading', { level: 1, name: 'Settings' }).id).toBe('settings-panel-title');
  });

  it('moves focus and selection with ArrowUp/ArrowDown/Home/End on the sidebar', async () => {
    const { navButton, page } = await mount();
    navButton('Appearance').focus();
    await fireEvent.keyDown(navButton('Appearance'), { key: 'ArrowDown' });
    await waitFor(() => expect(document.activeElement).toBe(navButton('Bars & clock')));
    expect(navButton('Bars & clock').getAttribute('aria-current')).toBe('page');
    expect(page('bars-clock').hasAttribute('hidden')).toBe(false);

    await fireEvent.keyDown(navButton('Bars & clock'), { key: 'End' });
    await waitFor(() => expect(document.activeElement).toBe(navButton('Advanced')));
    expect(navButton('Advanced').getAttribute('aria-current')).toBe('page');

    await fireEvent.keyDown(navButton('Advanced'), { key: 'ArrowUp' });
    await waitFor(() => expect(document.activeElement).toBe(navButton('Updates & power')));

    await fireEvent.keyDown(navButton('Updates & power'), { key: 'Home' });
    await waitFor(() => expect(document.activeElement).toBe(navButton('Get started')));
    expect(navButton('Get started').getAttribute('aria-current')).toBe('page');
    expect(page('advanced').hasAttribute('hidden')).toBe(true);
  });

  it('a page switch stops an active hotkey capture lease', async () => {
    const { navButton } = await mount();
    await fireEvent.click(navButton('Shortcuts'));
    const capture = await within(document.body).findByRole('button', { name: 'Capture Search shortcut' });
    await waitFor(() => expect((capture as HTMLButtonElement).disabled).toBe(false));
    capture.focus();
    await fireEvent.click(capture);
    await waitFor(() => expect(calls('begin_standard_hotkey_capture')).toHaveLength(1));
    await waitFor(() => expect(document.body.textContent).toContain('Listening for'));
    expect(calls('end_standard_hotkey_capture')).toHaveLength(0);

    await fireEvent.click(navButton('Appearance'));
    await waitFor(() => expect(calls('end_standard_hotkey_capture')).toHaveLength(1));
    expect((calls('end_standard_hotkey_capture')[0][1] as any).request.leaseId).toBe('lease-1');
  });
});

describe('Settings frame: keyboard and Escape rules', () => {
  it('Ctrl+F focuses Settings search and prevents the browser find', async () => {
    const { navButton, search } = await mount();
    navButton('Appearance').focus();
    const notPrevented = await fireEvent.keyDown(document.body, { key: 'f', ctrlKey: true });
    expect(notPrevented).toBe(false);
    expect(document.activeElement).toBe(search());
  });

  it('"/" focuses search outside editable targets but is typed normally inside an input', async () => {
    const { navButton, search } = await mount();
    navButton('Appearance').focus();
    await fireEvent.keyDown(navButton('Appearance'), { key: '/' });
    expect(document.activeElement).toBe(search());
    expect(search().value).toBe('');

    const user = userEvent.setup();
    await user.type(search(), '/x');
    expect(search().value).toBe('/x');
    expect(document.activeElement).toBe(search());
  });

  it('Escape clears a non-empty search first, then closes the panel through the hide IPC', async () => {
    const { search } = await mount();
    const user = userEvent.setup();
    await user.type(search(), 'clip');
    expect(search().value).toBe('clip');

    await fireEvent.keyDown(search(), { key: 'Escape' });
    expect(search().value).toBe('');
    expect(hides()).toHaveLength(0);

    await fireEvent.keyDown(search(), { key: 'Escape' });
    await waitFor(() => expect(hides()).toHaveLength(1));
  });

  it('Escape clears results even when focus has left the search field', async () => {
    const { search, navButton } = await mount();
    const user = userEvent.setup();
    await user.type(search(), 'clip');
    navButton('Appearance').focus();
    await fireEvent.keyDown(navButton('Appearance'), { key: 'Escape' });
    expect(search().value).toBe('');
    expect(hides()).toHaveLength(0);
  });

  it('swallows repeated Escape and leaves the panel open', async () => {
    const { navButton } = await mount();
    navButton('Appearance').focus();
    const notPrevented = await fireEvent.keyDown(navButton('Appearance'), { key: 'Escape', repeat: true });
    expect(notPrevented).toBe(false);
    expect(hides()).toHaveLength(0);
  });

  it('does not close the frame while a modal drawer or dialog is open', async () => {
    const { navButton } = await mount();
    const modal = document.createElement('div');
    modal.setAttribute('aria-modal', 'true');
    document.body.append(modal);
    try {
      navButton('Appearance').focus();
      await fireEvent.keyDown(navButton('Appearance'), { key: 'Escape' });
      expect(hides()).toHaveLength(0);
    } finally {
      modal.remove();
    }
    await fireEvent.keyDown(navButton('Appearance'), { key: 'Escape' });
    await waitFor(() => expect(hides()).toHaveLength(1));
  });
});

describe('Settings frame: registry search', () => {
  it('typing "clipboard" lists Settings results with a breadcrumb option and a result count', async () => {
    const { view, search } = await mount();
    const user = userEvent.setup();
    await user.type(search(), 'clipboard');
    const list = await view.findByRole('listbox', { name: 'Settings results' });
    const options = within(list).getAllByRole('option');
    const expected = searchSettings('clipboard');
    expect(options).toHaveLength(expected.length);
    const clipboard = options.find((option) => option.textContent?.includes('Search & automation › Search › Clipboard history'));
    expect(clipboard).toBeTruthy();
    expect(view.container.textContent).toMatch(new RegExp(expected.length === 1 ? '\\b1 result\\b' : `\\b${expected.length} results\\b`));
  });

  it('shows "No settings match" for nonsense', async () => {
    const { view, search } = await mount();
    const user = userEvent.setup();
    await user.type(search(), 'zzqxjvv');
    expect(await view.findByText(/No settings match/)).toBeTruthy();
    expect(view.queryByRole('listbox', { name: 'Settings results' })).toBeNull();
  });

  it('an empty query shows one browse tile per page', async () => {
    const { view, nav, search } = await mount();
    expect(search().value).toBe('');
    expect(view.queryByRole('listbox', { name: 'Settings results' })).toBeNull();
    const tiles = view.getAllByRole('button').filter((button) => !nav.contains(button) && !button.closest('section[data-settings-page]') && !button.closest('header'));
    for (const page of SETTINGS_PAGES) {
      expect(tiles.some((tile) => pageNamePattern(page.label).test((tile.getAttribute('aria-label') ?? tile.textContent ?? '').trim())), page.label).toBe(true);
    }
  });

  it('activating a non-inline result switches page and highlights its row', async () => {
    const { view, navButton, page, search } = await mount();
    const target = SETTINGS_REGISTRY.find((entry) => entry.page === 'shortcuts' && !entry.inline);
    expect(target, 'a non-inline Shortcuts registry entry').toBeTruthy();
    const user = userEvent.setup();
    await user.type(search(), target!.label);
    const list = await view.findByRole('listbox', { name: 'Settings results' });
    const option = within(list).getAllByRole('option').find((candidate) => candidate.textContent?.includes(settingsBreadcrumb(target!)));
    expect(option, settingsBreadcrumb(target!)).toBeTruthy();
    expect(navButton('Appearance').getAttribute('aria-current')).toBe('page');

    await fireEvent.click(option!);
    await waitFor(() => expect(navButton('Shortcuts').getAttribute('aria-current')).toBe('page'));
    expect(page('shortcuts').hasAttribute('hidden')).toBe(false);
    const row = view.container.querySelector(`[data-setting-id="${target!.id}"]`)!;
    await waitFor(() => expect(row.getAttribute('data-highlighted')).toBe('true'));
  });

  it('the inline Clipboard history toggle saves through the same IPC as the Search page switch', async () => {
    const { view, page, search } = await mount();
    expect(committed.search?.clipboardHistory ?? false).toBe(false);
    const user = userEvent.setup();
    await user.type(search(), 'clipboard');
    const list = await view.findByRole('listbox', { name: 'Settings results' });
    const option = within(list).getAllByRole('option').find((candidate) => candidate.textContent?.includes('Clipboard history'))!;
    const toggle = within(option).getByRole('switch', { name: /Clipboard history/ });
    expect(toggle.getAttribute('aria-checked')).toBe('false');

    await fireEvent.click(toggle);
    await waitFor(() => expect(calls('save_shell_settings')).toHaveLength(1));
    expect(saves[0].search.clipboardHistory).toBe(true);
    await waitFor(() => expect(within(page('search')).getByRole('switch', { name: 'Clipboard history', hidden: true }).getAttribute('aria-checked')).toBe('true'));
  });

  it('shows an unsaved dot on Shortcuts after staging a hotkey change and navigating away, without a prompt', async () => {
    committed.hotkeys = { ...committed.hotkeys, search: 'Alt+X' };
    const { view, navButton, page } = await mount();
    expect(view.container.textContent).not.toContain('Unsaved changes');
    await fireEvent.click(navButton('Shortcuts'));
    const reset = await within(page('shortcuts')).findByRole('button', { name: 'Reset shortcuts to defaults' });
    await fireEvent.click(reset);
    await waitFor(() => expect(within(page('shortcuts')).getByRole('button', { name: 'Capture Search shortcut' }).textContent).toContain('Ctrl+Space'));

    await fireEvent.click(navButton('Appearance'));
    expect(navButton('Appearance').getAttribute('aria-current')).toBe('page');
    expect(view.queryByRole('alertdialog')).toBeNull();
    expect(view.queryByRole('dialog')).toBeNull();
    expect(within(view.getByRole('navigation', { name: 'Settings sections' })).getByRole('button', { name: /^Shortcuts.*Unsaved changes/s })).toBeTruthy();
    expect(calls('save_shell_settings')).toHaveLength(0);
    expect(calls('save_standard_hotkeys')).toHaveLength(0);

    await fireEvent.click(navButton('Shortcuts'));
    expect(within(page('shortcuts')).getByRole('button', { name: 'Capture Search shortcut' }).textContent).toContain('Ctrl+Space');
  });
});
