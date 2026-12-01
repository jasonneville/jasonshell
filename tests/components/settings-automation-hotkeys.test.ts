// Tier 3 item 4 (U) RED component tests (mocked IPC): Settings > Automation switches and Settings > Keyboard shortcuts > Custom shortcuts.
// Contract: item4-contract.md section U. Production-mounted SettingsPanelSurface; only the native boundary is replaced.
// Needed: `ShellSettings.automation`, `ShellSettings.customHotkeys`, `save_standard_hotkeys` request `{ hotkeys, customHotkeys, revision }`,
// the settings-only `list_hotkey_action_targets` command, and capture events whose `action` may be `custom:<id>`.
import type { RenderResult } from '@testing-library/svelte';
import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { tick } from 'svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { renderSettingsOn } from '../support/settingsPageHarness';
import { defaultShellSettings } from '../../src/lib/settings';
import { createSettingsFeed } from '../support/settingsFeed';
import type { FakeStateFeed } from '../support/mockStateFeed';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: (name: string, handler: unknown) => tauriMocks().listen(name, handler, { target: { kind: 'WebviewWindow', label: 'settings-panel' } }) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

type Custom = { id: string; binding: string; action: string; target: string | null };

const STANDARD = ['search', 'terminal', 'stackBrowser', 'speechTranscription', 'snipping', 'processManager', 'settings', 'quickCommands'];
const TARGETS = {
  quickCommands: [{ id: 'build', label: 'Build' }, { id: 'deploy-prod', label: 'Deploy to Prod' }],
  themes: [{ id: 'base-dark', label: 'Base Dark', custom: false }, { id: 'tokyo-night', label: 'Tokyo Night', custom: false }],
  snapActions: [{ id: 'left', label: 'Left half' }, { id: 'top-right', label: 'Top right quarter' }]
};

let committed: any;
let feed: FakeStateFeed;
let saves: any[];
let hotkeySaves: any[];
let order: string[];
let failHotkeySave: string | null;
let inactive: Array<{ action: string; reason: string }>;
let lease: any;
let leaseCounter: number;
let revision: number;
const handlers = new Map<string, Set<{ handler: (event: any) => void; target: any }>>();

function status() {
  const standard = STANDARD.map((action, index) => ({ action, id: index + 1, binding: committed.hotkeys[action], active: true, reason: null as string | null, state: 'active' }));
  const custom = ((committed.customHotkeys ?? []) as Custom[]).map((entry, index) => {
    const off = inactive.find((item) => item.action === `custom:${entry.id}`);
    return { action: `custom:${entry.id}`, id: 101 + index, binding: entry.binding, active: !off, reason: off?.reason ?? null, state: off ? 'inactive' : 'active' };
  });
  return { revision, bindings: [...standard, ...custom] };
}

function nativeCapture(action: string, binding: string) {
  const payload = { ...lease, action, binding, sequence: lease.sequence + 1 };
  lease.sequence = payload.sequence;
  for (const entry of handlers.get('standard-hotkeys:capture') ?? []) {
    const target = entry.target;
    if (!target || target.kind === 'Any' || target.label === 'settings-panel') entry.handler({ payload });
  }
}

beforeEach(() => {
  localStorage.clear();
  committed = defaultShellSettings();
  // Rust owns the settings: every frame is projected from what it has committed, and each commit announces itself.
  feed = createSettingsFeed();
  feed.project('settings', () => structuredClone(committed));
  saves = [];
  hotkeySaves = [];
  order = [];
  failHotkeySave = null;
  inactive = [];
  lease = null;
  leaseCounter = 0;
  revision = 1;
  handlers.clear();
  tauriMocks().listen.mockImplementation(async (name, handler, options) => {
    const entries = handlers.get(name) ?? new Set();
    handlers.set(name, entries);
    const entry = { handler, target: options?.target };
    entries.add(entry);
    return () => entries.delete(entry);
  });
  tauriMocks().invoke.mockImplementation(feed.wrap(async (command: string, args?: Record<string, any>) => {
    if (command === 'get_standard_hotkey_status') return status();
    if (command === 'list_hotkey_action_targets') return structuredClone(TARGETS);
    if (command === 'begin_standard_hotkey_capture') {
      order.push('begin');
      revision += 1;
      lease = { leaseId: `lease-${++leaseCounter}`, revision: Number(args?.request?.revision), sequence: 0, expiresInMs: 2000, registeredBindings: [...Object.values(committed.hotkeys), ...(committed.customHotkeys ?? []).map((entry: Custom) => entry.binding)] };
      return { ...lease };
    }
    if (command === 'renew_standard_hotkey_capture') return { ...lease };
    if (command === 'end_standard_hotkey_capture') { order.push('end'); revision += 1; return null; }
    if (command === 'save_standard_hotkeys') {
      order.push('save');
      hotkeySaves.push(structuredClone(args?.request));
      if (args?.request?.revision !== revision) throw new Error('Shortcut status changed; refresh and retry Save');
      if (failHotkeySave) throw new Error(failHotkeySave);
      committed = { ...committed, hotkeys: structuredClone(args?.request?.hotkeys), customHotkeys: structuredClone(args?.request?.customHotkeys) };
      revision += 1;
      feed.publish('settings', null);
      return { committed: true, settings: structuredClone(committed), status: status(), statusError: null };
    }
    if (command === 'save_shell_settings') {
      saves.push(structuredClone(args?.settings));
      committed = structuredClone(args?.settings);
      feed.publish('settings', null);
      return structuredClone(committed);
    }
    if (command === 'list_search_plugins') return { plugins: [], loadErrors: [] };
    if (command === 'hide_settings_panel') return null;
    throw new Error(`Unexpected IPC: ${command}`);
  }, 'settings-panel'));
});

async function mount() {
  const view = await renderSettingsOn('Shortcuts');
  const region = within(view.getByRole('region', { name: 'Keyboard shortcuts' }));
  await waitFor(() => expect((region.getByRole('button', { name: 'Capture Search shortcut' }) as HTMLButtonElement).disabled).toBe(false));
  return { view, region };
}

function custom(id: string, binding: string, action = 'setMute', target: string | null = 'toggle'): Custom {
  return { id, binding, action, target };
}

async function captureOn(button: HTMLElement, key: string, mods: { altKey?: boolean; ctrlKey?: boolean }) {
  button.focus();
  await fireEvent.click(button);
  await waitFor(() => expect(order).toContain('begin'));
  // The lease is held once the section reports it is listening (the begin reply has landed).
  await waitFor(() => expect(document.body.textContent).toContain('Listening for'));
  await tick();
  await fireEvent.keyDown(button, { key: key.toLowerCase(), code: `Key${key}`, ...mods });
}

const addRow = async (region: ReturnType<typeof within>) => {
  await userEvent.setup().click(region.getByRole('button', { name: 'Add custom shortcut' }));
};

// ---------------------------------------------------------------- defaults

describe('renderer settings defaults', () => {
  it('default to automation off and no custom shortcuts', () => {
    const defaults = defaultShellSettings() as any;
    expect(defaults.automation).toEqual({ allowMutations: false, allowVoiceMutations: false });
    expect(defaults.customHotkeys).toEqual([]);
  });
});

// ---------------------------------------------------------------- Automation switches

describe('Settings > Automation', () => {
  const section = (view: RenderResult<any>) => within(view.getByRole('region', { name: 'Automation' }) as HTMLElement);
  async function ready(view: RenderResult<any>) {
    await waitFor(() => expect(section(view).getByRole('switch', { name: 'Allow automation to make changes' }).hasAttribute('disabled')).toBe(false));
    return section(view);
  }

  it('shows two labelled switches, both off by default, that say what they unlock', async () => {
    const view = await renderSettingsOn('Automation');
    const automation = await ready(view);
    for (const name of ['Allow automation to make changes', 'Allow voice commands to make changes']) {
      const toggle = automation.getByRole('switch', { name });
      expect(toggle.getAttribute('aria-checked')).toBe('false');
      const help = document.getElementById(toggle.getAttribute('aria-describedby') ?? '')?.textContent?.toLowerCase() ?? '';
      expect(help.length).toBeGreaterThan(20);
    }
    const cliHelp = document.getElementById(automation.getByRole('switch', { name: 'Allow automation to make changes' }).getAttribute('aria-describedby')!)!.textContent!;
    for (const fact of ['--allow-local-automation', 'Quick Command', 'volume', 'theme']) expect(cliHelp, fact).toContain(fact);
    const voiceHelp = document.getElementById(automation.getByRole('switch', { name: 'Allow voice commands to make changes' }).getAttribute('aria-describedby')!)!.textContent!;
    expect(voiceHelp.toLowerCase()).toContain('voice');
    expect(voiceHelp.toLowerCase()).toContain('navigation');
  });

  it('reflects stored values and is disabled until settings load', async () => {
    committed.automation = { allowMutations: true, allowVoiceMutations: false };
    const view = await renderSettingsOn('Automation');
    const automation = await ready(view);
    expect(automation.getByRole('switch', { name: 'Allow automation to make changes' }).getAttribute('aria-checked')).toBe('true');
    expect(automation.getByRole('switch', { name: 'Allow voice commands to make changes' }).getAttribute('aria-checked')).toBe('false');
  });

  it('turning automation on asks first; Cancel saves nothing and leaves it off', async () => {
    const view = await renderSettingsOn('Automation');
    const automation = await ready(view);
    const user = userEvent.setup();
    await user.click(automation.getByRole('switch', { name: 'Allow automation to make changes' }));
    const dialog = await view.findByRole('alertdialog', { name: 'Allow automation to make changes?' });
    expect(dialog.textContent).toContain('--allow-local-automation');
    await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(view.queryByRole('alertdialog')).toBeNull());
    expect(saves).toHaveLength(0);
    expect(automation.getByRole('switch', { name: 'Allow automation to make changes' }).getAttribute('aria-checked')).toBe('false');
  });

  it('confirming saves once and changes only automation.allowMutations', async () => {
    const view = await renderSettingsOn('Automation');
    const automation = await ready(view);
    const before = structuredClone(committed);
    const user = userEvent.setup();
    await user.click(automation.getByRole('switch', { name: 'Allow automation to make changes' }));
    const dialog = await view.findByRole('alertdialog', { name: 'Allow automation to make changes?' });
    await user.click(within(dialog).getByRole('button', { name: 'Allow changes' }));
    await waitFor(() => expect(saves).toHaveLength(1));
    const expected = structuredClone(before);
    expected.automation = { allowMutations: true, allowVoiceMutations: false };
    expect(saves[0]).toEqual(expected);
    await waitFor(() => expect(automation.getByRole('switch', { name: 'Allow automation to make changes' }).getAttribute('aria-checked')).toBe('true'));
  });

  it('turning it off saves immediately with no dialog', async () => {
    committed.automation = { allowMutations: true, allowVoiceMutations: true };
    const view = await renderSettingsOn('Automation');
    const automation = await ready(view);
    await userEvent.setup().click(automation.getByRole('switch', { name: 'Allow automation to make changes' }));
    await waitFor(() => expect(saves).toHaveLength(1));
    expect(saves[0].automation).toEqual({ allowMutations: false, allowVoiceMutations: true });
    expect(view.queryByRole('alertdialog')).toBeNull();
  });

  it('voice mutations have their own confirmation and their own flag', async () => {
    const view = await renderSettingsOn('Automation');
    const automation = await ready(view);
    const user = userEvent.setup();
    await user.click(automation.getByRole('switch', { name: 'Allow voice commands to make changes' }));
    const dialog = await view.findByRole('alertdialog', { name: 'Allow voice commands to make changes?' });
    await user.click(within(dialog).getByRole('button', { name: 'Allow changes' }));
    await waitFor(() => expect(saves).toHaveLength(1));
    expect(saves[0].automation).toEqual({ allowMutations: false, allowVoiceMutations: true });
  });

  it('Escape closes the confirmation without saving and returns focus to the switch', async () => {
    const view = await renderSettingsOn('Automation');
    const automation = await ready(view);
    const toggle = automation.getByRole('switch', { name: 'Allow automation to make changes' });
    await userEvent.setup().click(toggle);
    await view.findByRole('alertdialog');
    await userEvent.setup().keyboard('{Escape}');
    await waitFor(() => expect(view.queryByRole('alertdialog')).toBeNull());
    expect(saves).toHaveLength(0);
    expect(document.activeElement).toBe(toggle);
  });

  it('a failed save reverts the switch and says so', async () => {
    const view = await renderSettingsOn('Automation');
    const automation = await ready(view);
    const original = tauriMocks().invoke.getMockImplementation()!;
    tauriMocks().invoke.mockImplementation(async (command: string, args?: any) => {
      if (command === 'save_shell_settings') throw new Error('Settings could not be saved.');
      return original(command, args);
    });
    const user = userEvent.setup();
    await user.click(automation.getByRole('switch', { name: 'Allow automation to make changes' }));
    await user.click(within(await view.findByRole('alertdialog')).getByRole('button', { name: 'Allow changes' }));
    await waitFor(() => expect(automation.getByRole('switch', { name: 'Allow automation to make changes' }).getAttribute('aria-checked')).toBe('false'));
    expect(within(view.getByRole('region', { name: 'Automation' })).getByRole('alert').textContent).toContain('could not be saved');
  });

  it('the shortcut Save never carries or changes the automation flags', async () => {
    committed.automation = { allowMutations: true, allowVoiceMutations: true };
    const { region } = await mount();
    await captureOn(region.getByRole('button', { name: 'Capture Search shortcut' }), 'K', { altKey: true });
    await userEvent.setup().click(region.getByRole('button', { name: 'Save shortcuts' }));
    await waitFor(() => expect(hotkeySaves).toHaveLength(1));
    expect(Object.keys(hotkeySaves[0]).sort()).toEqual(['customHotkeys', 'hotkeys', 'revision']);
    expect(committed.automation).toEqual({ allowMutations: true, allowVoiceMutations: true });
  });
});

// ---------------------------------------------------------------- Custom shortcuts

describe('Settings > Keyboard shortcuts > Custom shortcuts', () => {
  it('starts empty with a count, an add button and the eight standard rows untouched', async () => {
    const { region } = await mount();
    expect(region.getByRole('heading', { name: 'Custom shortcuts' })).toBeTruthy();
    expect(region.getByText('0 of 16')).toBeTruthy();
    expect((region.getByRole('button', { name: 'Add custom shortcut' }) as HTMLButtonElement).disabled).toBe(false);
    expect(region.queryByRole('button', { name: /Capture custom shortcut/ })).toBeNull();
    expect(region.getAllByRole('button', { name: /^Capture .* shortcut$/ }).filter((b) => !/custom|Voice/.test(b.getAttribute('aria-label') ?? ''))).toHaveLength(8);
  });

  it('renders committed custom shortcuts as rows with their binding, action and target', async () => {
    committed.customHotkeys = [custom('mute-key', 'Alt+M'), custom('run-build', 'Alt+B', 'runQuickCommand', 'build')];
    const { region } = await mount();
    expect(region.getByRole('button', { name: 'Capture custom shortcut 1' }).textContent).toContain('Alt+M');
    expect(region.getByRole('button', { name: 'Capture custom shortcut 2' }).textContent).toContain('Alt+B');
    expect((region.getByRole('combobox', { name: 'Action for custom shortcut 2' }) as HTMLSelectElement).selectedOptions[0].textContent).toBe('Run Quick Command');
    await waitFor(() => expect((region.getByRole('combobox', { name: 'Target for custom shortcut 2' }) as HTMLSelectElement).selectedOptions[0].textContent).toBe('Build'));
    expect(region.getByText('2 of 16')).toBeTruthy();
  });

  it('adding a row needs an action and a captured shortcut before Save is allowed', async () => {
    const { region } = await mount();
    await addRow(region);
    const capture = region.getByRole('button', { name: 'Capture custom shortcut 1' });
    expect(capture.textContent).toContain('Not set');
    await userEvent.setup().click(region.getByRole('button', { name: 'Save shortcuts' }));
    expect(hotkeySaves).toHaveLength(0);
    expect(region.getByText(/Choose a shortcut for custom shortcut 1/)).toBeTruthy();
  });

  it('the action list offers the bindable actions and never dictation, voice or read-only verbs', async () => {
    const { region } = await mount();
    await addRow(region);
    const options = Array.from((region.getByRole('combobox', { name: 'Action for custom shortcut 1' }) as HTMLSelectElement).options).map((option) => option.textContent);
    for (const label of ['Open Search', 'Open Terminal', 'Open Stack Browser', 'Open Quick Commands', 'Open Settings', 'Open Process Manager', 'Start screen snip', 'Run Quick Command', 'Stop Quick Command', 'Set volume', 'Mute or unmute', 'Switch theme', 'Snap window', 'Open folder in Stack Browser']) {
      expect(options, label).toContain(label);
    }
    for (const forbidden of [/dictation/i, /speech/i, /voice/i, /status/i, /list/i, /workspace/i, /delete/i]) {
      expect(options.some((label) => forbidden.test(label ?? '')), String(forbidden)).toBe(false);
    }
  });

  it('a Quick Command row picks its target from the settings-only target list and saves id, binding and action', async () => {
    const { region } = await mount();
    const user = userEvent.setup();
    await addRow(region);
    await user.selectOptions(region.getByRole('combobox', { name: 'Action for custom shortcut 1' }), 'Run Quick Command');
    const target = await region.findByRole('combobox', { name: 'Target for custom shortcut 1' });
    await waitFor(() => expect(Array.from((target as HTMLSelectElement).options).map((o) => o.textContent)).toEqual(expect.arrayContaining(['Build', 'Deploy to Prod'])));
    await user.selectOptions(target, 'Deploy to Prod');
    await captureOn(region.getByRole('button', { name: 'Capture custom shortcut 1' }), 'X', { altKey: true });
    await waitFor(() => expect(region.getByRole('button', { name: 'Capture custom shortcut 1' }).textContent).toContain('Alt+X'));
    expect(hotkeySaves).toHaveLength(0);
    await user.click(region.getByRole('button', { name: 'Save shortcuts' }));
    await waitFor(() => expect(hotkeySaves).toHaveLength(1));
    const request = hotkeySaves[0];
    expect(request.customHotkeys).toHaveLength(1);
    expect(request.customHotkeys[0]).toEqual({ id: expect.stringMatching(/^[a-z0-9]+(-[a-z0-9]+)*$/), binding: 'Alt+X', action: 'runQuickCommand', target: 'deploy-prod' });
    expect(request.customHotkeys[0].id.length).toBeLessThanOrEqual(32);
    expect(Object.keys(request.hotkeys).sort()).toEqual([...STANDARD].sort());
    expect(region.getByText('Shortcuts saved.')).toBeTruthy();
  });

  it('the capture lease is released before the Save request, using the same capture commands as the standard rows', async () => {
    const { region } = await mount();
    await addRow(region);
    await captureOn(region.getByRole('button', { name: 'Capture custom shortcut 1' }), 'X', { altKey: true });
    await userEvent.setup().click(region.getByRole('button', { name: 'Save shortcuts' }));
    await waitFor(() => expect(hotkeySaves).toHaveLength(1));
    expect(order.indexOf('begin')).toBeGreaterThanOrEqual(0);
    expect(order.lastIndexOf('end')).toBeLessThan(order.indexOf('save'));
  });

  it('volume, mute, theme, snap and folder rows each offer the right target control', async () => {
    const { region } = await mount();
    const user = userEvent.setup();
    const action = (n: number) => region.getByRole('combobox', { name: `Action for custom shortcut ${n}` });
    for (let i = 0; i < 5; i++) await addRow(region);
    await user.selectOptions(action(1), 'Set volume');
    const volume = region.getByRole('spinbutton', { name: 'Target for custom shortcut 1' }) as HTMLInputElement;
    expect([volume.min, volume.max]).toEqual(['0', '100']);
    await user.selectOptions(action(2), 'Mute or unmute');
    expect(Array.from((region.getByRole('combobox', { name: 'Target for custom shortcut 2' }) as HTMLSelectElement).options).map((o) => o.textContent)).toEqual(['Mute', 'Unmute', 'Toggle mute']);
    await user.selectOptions(action(3), 'Switch theme');
    await waitFor(() => expect(Array.from((region.getByRole('combobox', { name: 'Target for custom shortcut 3' }) as HTMLSelectElement).options).map((o) => o.textContent)).toContain('Tokyo Night'));
    await user.selectOptions(action(4), 'Snap window');
    await waitFor(() => expect(Array.from((region.getByRole('combobox', { name: 'Target for custom shortcut 4' }) as HTMLSelectElement).options).map((o) => o.textContent)).toContain('Top right quarter'));
    await user.selectOptions(action(5), 'Open folder in Stack Browser');
    expect(region.getByRole('textbox', { name: 'Target for custom shortcut 5' })).toBeTruthy();
    // Navigation actions have no target control at all.
    await user.selectOptions(action(5), 'Open Search');
    expect(region.queryByRole('textbox', { name: 'Target for custom shortcut 5' })).toBeNull();
  });

  it('a folder target must look like a local path; UNC and device paths are refused before Save', async () => {
    const { region } = await mount();
    const user = userEvent.setup();
    await addRow(region);
    await user.selectOptions(region.getByRole('combobox', { name: 'Action for custom shortcut 1' }), 'Open folder in Stack Browser');
    const path = region.getByRole('textbox', { name: 'Target for custom shortcut 1' });
    await captureOn(region.getByRole('button', { name: 'Capture custom shortcut 1' }), 'X', { altKey: true });
    for (const bad of ['\\\\server\\share', '\\\\?\\C:\\x', 'relative', 'C:\\a\\..\\b']) {
      await user.clear(path);
      await user.type(path, bad.replace(/[{[]/g, '$&$&'));
      await user.click(region.getByRole('button', { name: 'Save shortcuts' }));
      expect(hotkeySaves, bad).toHaveLength(0);
      expect(region.getAllByText(/local folder path/i).length, bad).toBeGreaterThan(0);
    }
    await user.clear(path);
    await user.type(path, 'C:\\Users\\me\\Projects');
    await user.click(region.getByRole('button', { name: 'Save shortcuts' }));
    await waitFor(() => expect(hotkeySaves).toHaveLength(1));
    expect(hotkeySaves[0].customHotkeys[0].target).toBe('C:\\Users\\me\\Projects');
  });

  it('a custom shortcut equal to a standard one is refused with both owners named and nothing is saved', async () => {
    const { region } = await mount();
    await addRow(region);
    await captureOn(region.getByRole('button', { name: 'Capture custom shortcut 1' }), 'X', { altKey: true });
    await captureOn(region.getByRole('button', { name: 'Capture Search shortcut' }), 'X', { altKey: true });
    await waitFor(() => expect(region.getByRole('button', { name: 'Capture Search shortcut' }).textContent).toContain('Alt+X'));
    await userEvent.setup().click(region.getByRole('button', { name: 'Save shortcuts' }));
    const message = (await region.findAllByText(/Duplicate shortcut/))[0].textContent ?? '';
    expect(message).toContain('Alt+X');
    expect(message).toContain('Search');
    expect(message).toContain('custom shortcut 1');
    expect(hotkeySaves).toHaveLength(0);
  });

  it('two custom shortcuts cannot share a chord, and a chord held by another custom row arrives through the native event', async () => {
    committed.customHotkeys = [custom('first', 'Alt+M')];
    const { region } = await mount();
    await addRow(region);
    const second = region.getByRole('button', { name: 'Capture custom shortcut 2' });
    second.focus();
    await fireEvent.click(second);
    await waitFor(() => expect(lease).not.toBeNull());
    await tick();
    // Alt+M is registered by custom row 1: the local key press is ignored, only the targeted native event stages it.
    await fireEvent.keyDown(second, { key: 'm', code: 'KeyM', altKey: true });
    expect(second.textContent).not.toContain('Alt+M');
    nativeCapture('custom:first', 'Alt+M');
    await waitFor(() => expect(second.textContent).toContain('Alt+M'));
    await userEvent.setup().click(region.getByRole('button', { name: 'Save shortcuts' }));
    expect((await region.findAllByText(/Duplicate shortcut/))[0].textContent).toContain('custom shortcut');
    expect(hotkeySaves).toHaveLength(0);
  });

  it('Windows-reserved chords are refused when captured', async () => {
    const { region } = await mount();
    await addRow(region);
    const button = region.getByRole('button', { name: 'Capture custom shortcut 1' });
    await captureOn(button, 'C', { ctrlKey: true });
    expect((await region.findAllByText(/reserved by Windows/i)).length).toBeGreaterThan(0);
    expect(button.textContent).not.toContain('Ctrl+C');
    expect(hotkeySaves).toHaveLength(0);
  });

  it('caps the list at sixteen, disables Add with an explanation and re-enables it after a removal', async () => {
    const letters = 'EFGHIJKLMNOPQRTU';
    committed.customHotkeys = Array.from({ length: 16 }, (_, index) => custom(`k${index}`, `Ctrl+${letters[index]}`));
    const { region } = await mount();
    expect(region.getByText('16 of 16')).toBeTruthy();
    const add = region.getByRole('button', { name: 'Add custom shortcut' }) as HTMLButtonElement;
    expect(add.disabled).toBe(true);
    expect(region.getByText(/up to 16/i)).toBeTruthy();
    await userEvent.setup().click(region.getByRole('button', { name: 'Remove custom shortcut 16' }));
    expect(region.getByText('15 of 16')).toBeTruthy();
    expect(add.disabled).toBe(false);
  });

  it('removing a row is staged until Save; Cancel brings it back and Save sends the shorter list', async () => {
    committed.customHotkeys = [custom('a', 'Alt+M'), custom('b', 'Alt+N')];
    const { region } = await mount();
    const user = userEvent.setup();
    await user.click(region.getByRole('button', { name: 'Remove custom shortcut 1' }));
    expect(region.getByText('1 of 16')).toBeTruthy();
    expect(hotkeySaves).toHaveLength(0);
    await user.click(region.getByRole('button', { name: 'Cancel' }));
    expect(region.getByText('2 of 16')).toBeTruthy();
    await user.click(region.getByRole('button', { name: 'Remove custom shortcut 1' }));
    await user.click(region.getByRole('button', { name: 'Save shortcuts' }));
    await waitFor(() => expect(hotkeySaves).toHaveLength(1));
    expect(hotkeySaves[0].customHotkeys.map((entry: Custom) => entry.id)).toEqual(['b']);
  });

  it('Reset stages the standard defaults and an empty custom list, and Cancel undoes it', async () => {
    committed.customHotkeys = [custom('a', 'Alt+M')];
    const { region } = await mount();
    const user = userEvent.setup();
    await user.click(region.getByRole('button', { name: 'Reset shortcuts to defaults' }));
    expect(region.getByText('0 of 16')).toBeTruthy();
    expect(hotkeySaves).toHaveLength(0);
    await user.click(region.getByRole('button', { name: 'Cancel' }));
    expect(region.getByText('1 of 16')).toBeTruthy();
  });

  it('a registration failure keeps the draft, shows the native per-binding message and persists nothing', async () => {
    failHotkeySave = 'Shortcut registration failed: Alt+X (custom shortcut 1): already in use by another application. Previous shortcuts restored.';
    const { region } = await mount();
    await addRow(region);
    await captureOn(region.getByRole('button', { name: 'Capture custom shortcut 1' }), 'X', { altKey: true });
    await userEvent.setup().click(region.getByRole('button', { name: 'Save shortcuts' }));
    const alert = await region.findByRole('alert');
    expect(alert.textContent).toContain('Alt+X');
    expect(alert.textContent).toContain('already in use');
    expect(committed.customHotkeys).toEqual([]);
    expect(region.getByRole('button', { name: 'Capture custom shortcut 1' }).textContent).toContain('Alt+X');
  });

  it('a custom binding that is not active at runtime is reported next to its row', async () => {
    committed.customHotkeys = [custom('taken', 'Alt+M')];
    inactive = [{ action: 'custom:taken', reason: 'Another application already uses this shortcut.' }];
    const { region } = await mount();
    const note = await region.findByText(/Custom shortcut 1 \(Alt\+M\) inactive/);
    expect(note.textContent).toContain('Another application already uses this shortcut.');
  });
});

// ---------------------------------------------------------------- Voice command shortcut

describe('Settings > Keyboard shortcuts > Voice command shortcut', () => {
  it('is a dedicated row that is unset by default and explains what it does', async () => {
    const { region } = await mount();
    const button = region.getByRole('button', { name: 'Capture Voice command shortcut' });
    expect(button.textContent).toContain('Not set');
    const describedBy = button.getAttribute('aria-describedby');
    expect(describedBy).toBeTruthy();
  });

  it('capturing it saves a toggleVoiceCommand binding without a target and it counts toward the sixteen', async () => {
    const { region } = await mount();
    await captureOn(region.getByRole('button', { name: 'Capture Voice command shortcut' }), 'V', { altKey: true });
    await waitFor(() => expect(region.getByRole('button', { name: 'Capture Voice command shortcut' }).textContent).toContain('Alt+V'));
    expect(region.getByText('1 of 16')).toBeTruthy();
    await userEvent.setup().click(region.getByRole('button', { name: 'Save shortcuts' }));
    await waitFor(() => expect(hotkeySaves).toHaveLength(1));
    expect(hotkeySaves[0].customHotkeys).toEqual([{ id: expect.any(String), binding: 'Alt+V', action: 'toggleVoiceCommand', target: null }]);
    // The generic list shows no extra row for it.
    expect(region.queryByRole('combobox', { name: 'Action for custom shortcut 1' })).toBeNull();
  });

  it('an existing voice binding loads into the dedicated row, not the generic list, and can be cleared', async () => {
    committed.customHotkeys = [custom('voice', 'Alt+V', 'toggleVoiceCommand', null), custom('mute-key', 'Alt+M')];
    const { region } = await mount();
    expect(region.getByRole('button', { name: 'Capture Voice command shortcut' }).textContent).toContain('Alt+V');
    expect(region.getByRole('button', { name: 'Capture custom shortcut 1' }).textContent).toContain('Alt+M');
    expect(region.queryByRole('button', { name: 'Capture custom shortcut 2' })).toBeNull();
    await userEvent.setup().click(region.getByRole('button', { name: 'Clear Voice command shortcut' }));
    await userEvent.setup().click(region.getByRole('button', { name: 'Save shortcuts' }));
    await waitFor(() => expect(hotkeySaves).toHaveLength(1));
    expect(hotkeySaves[0].customHotkeys.map((entry: Custom) => entry.id)).toEqual(['mute-key']);
  });

  it('is not selectable as an action of a generic row, so only one voice binding can exist', async () => {
    const { region } = await mount();
    await addRow(region);
    const options = Array.from((region.getByRole('combobox', { name: 'Action for custom shortcut 1' }) as HTMLSelectElement).options).map((o) => o.textContent ?? '');
    expect(options.some((label) => /voice/i.test(label))).toBe(false);
  });
});
