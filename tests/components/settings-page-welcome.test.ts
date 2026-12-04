// PRD-55: the "Get started" Settings page (first-run tour + hotkey cheat sheet), its landing rule, persistence and search entries.
// Production-mounted Settings; only the native boundary (Tauri IPC, Rust-owned state feed and ui-state) is replaced.
import { cleanup, fireEvent, waitFor, within } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { SETTINGS_PAGES, SETTINGS_GROUPS, DEFAULT_SETTINGS_PAGE } from '../../src/features/settings/settingsPages';
import { SETTINGS_REGISTRY, searchSettings } from '../../src/features/settings/settingsRegistry';
import { SURFACE_SHOWN_EVENT } from '../../src/ipc/surfaceVisuals';
import { setUiStateClientForTests } from '../../src/lib/uiState';
import * as onboardingModule from '../../src/features/onboarding/onboarding';
import { ONBOARDING_VERSION, isOnboardingComplete, resetOnboardingForTests } from '../../src/features/onboarding/onboarding';
import { installSettingsIpc, mountSettings, type PageHarness } from '../support/settingsPageHarness';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

const STEPS = ['The bars', 'Search', 'Stack Browser', 'Quick Commands & terminal', 'Speech', 'Snipping', 'Settings'];
let h: PageHarness;

function install(options: { onboarding?: 'complete' | 'fresh'; seed?: unknown; configure?: (harness: PageHarness) => void } = {}) {
  h = installSettingsIpc((harness) => {
    if (options.seed !== undefined) harness.ui!.seed('preferences', options.seed);
    options.configure?.(harness);
  }, { uiState: true, onboarding: options.onboarding ?? 'fresh' });
}
// Settings lands on Get started once per boot (module latch in the settings window); each test is a new boot.
// Called through the namespace so a missing export fails the landing tests instead of the whole file.
const resetSettingsLandingForTests = () => (onboardingModule as Record<string, unknown> & { resetSettingsLandingForTests?: () => void }).resetSettingsLandingForTests?.();
beforeEach(() => { localStorage.clear(); resetOnboardingForTests(); resetSettingsLandingForTests(); install(); });

async function open(options: { lands?: boolean } = {}) {
  const mounted = await mountSettings(h);
  // Settings are loaded once the hidden Search page switch is enabled.
  await waitFor(() => expect(within(mounted.page('search')).getByRole('switch', { name: 'Clipboard history', hidden: true }).hasAttribute('disabled')).toBe(false));
  // The ui-state snapshot decides the landing page: wait until the window acknowledged it (a later landing is waited for by the tests).
  if (h.ui) await waitFor(() => expect(h.feed.ackCalls.some((ack) => ack.topic === 'ui-state')).toBe(true));
  // An incomplete tour lands on Get started (once per boot): wait for that before a test acts, unless the latch is already spent.
  const lands = options.lands ?? (!!h.ui && !isOnboardingComplete(h.ui.value('preferences')));
  const navButton = (label: string) => within(mounted.nav).getByRole('button', { name: new RegExp(`^${label.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(?![\\w&])`) });
  const current = () => within(mounted.nav).getAllByRole('button').find((button) => button.getAttribute('aria-current') === 'page')?.textContent?.trim() ?? null;
  if (lands) await waitFor(() => expect(current()).toBe('Get started'));
  return { ...mounted, navButton, current };
}
const tour = (page: HTMLElement) => within(page).getByRole('region', { name: 'Quick tour' });
const stepStatus = (page: HTMLElement) => within(tour(page)).getByRole('status').textContent!.trim();
const stepHeading = (page: HTMLElement) => within(tour(page)).getAllByRole('heading', { level: 3 }).map((heading) => heading.textContent!.trim());
const prefs = () => (h.ui!.value<any>('preferences') ?? {});
const shown = () => { for (const [name, handler] of tauriMocks().listen.mock.calls) if (name === SURFACE_SHOWN_EVENT) (handler as (event: unknown) => void)({ payload: {} }); };
const settle = (ms = 100) => new Promise((resolve) => setTimeout(resolve, ms));

describe('page registration', () => {
  it('adds "Get started" as the first page of Personalize, with an icon, and keeps Appearance the default page id', () => {
    expect(SETTINGS_PAGES.map((page) => page.id)).toEqual(['welcome', 'appearance', 'bars-clock', 'shortcuts', 'speech', 'search', 'automation', 'updates-power', 'advanced']);
    const welcome = SETTINGS_PAGES[0];
    expect(welcome).toMatchObject({ id: 'welcome', group: 'personalize', label: 'Get started' });
    expect(welcome.icon.length).toBeGreaterThan(0);
    expect(SETTINGS_GROUPS[0].id).toBe('personalize');
    expect(DEFAULT_SETTINGS_PAGE).toBe('appearance');
  });

  it('renders the nav button first and a section[data-settings-page="welcome"] with an H2', async () => {
    const { nav, page, navButton } = await open();
    expect(within(nav).getAllByRole('button')[0]).toBe(navButton('Get started'));
    expect(page('welcome')).toBeTruthy();
    expect(within(page('welcome')).getByRole('heading', { level: 2, name: 'Get started' })).toBeTruthy();
  });
});

describe('landing page', () => {
  it('a first run (confirmed snapshot, nothing saved) opens on Get started', async () => {
    const { page, current } = await open();
    await waitFor(() => expect(current()).toBe('Get started'));
    expect(page('welcome').hasAttribute('hidden')).toBe(false);
    expect(page('appearance').hasAttribute('hidden')).toBe(true);
  });

  it.each([
    ['completed this version', { onboarding: { completedVersion: ONBOARDING_VERSION } }, 'Appearance'],
    ['completed a newer version', { onboarding: { completedVersion: ONBOARDING_VERSION + 1 } }, 'Appearance'],
    ['garbage completedVersion', { onboarding: { completedVersion: 'done' } }, 'Get started'],
    ['older completedVersion', { onboarding: { completedVersion: 0 } }, 'Get started'],
    ['unrelated preferences only', { fontId: 'inter' }, 'Get started']
  ])('with preferences %s lands on %s', async (_name, seed, expected) => {
    install({ seed });
    const { current } = await open();
    if (expected === 'Get started') await waitFor(() => expect(current()).toBe(expected));
    else { await settle(); expect(current()).toBe(expected); }
  });

  it('keeps today\'s default page when Rust never confirmed a snapshot (no ui-state feed)', async () => {
    setUiStateClientForTests(null); // drop the client the previous install started: this boot has no ui-state at all
    h = installSettingsIpc();
    const { current, page } = await open();
    expect(current()).toBe('Appearance');
    expect(page('welcome').hasAttribute('hidden')).toBe(true);
  });

  it('lands on Get started only once per boot: a later show while still incomplete leaves the user where they are', async () => {
    const { navButton, current } = await open();
    await waitFor(() => expect(current()).toBe('Get started'));
    await fireEvent.click(navButton('Shortcuts'));
    expect(current()).toBe('Shortcuts');
    shown();
    await settle();
    expect(current()).toBe('Shortcuts');
    shown();
    await settle();
    expect(current()).toBe('Shortcuts');
  });

  it('a later show in the same boot leaves the default page alone too (user went back to Appearance)', async () => {
    const { navButton, current } = await open();
    await fireEvent.click(navButton('Appearance'));
    shown();
    await settle();
    expect(current()).toBe('Appearance');
  });

  it('a Settings surface mounted again in the same boot does not land again', async () => {
    const first = await open();
    await waitFor(() => expect(first.current()).toBe('Get started'));
    cleanup();
    const second = await open({ lands: false });
    await settle();
    expect(second.current()).toBe('Appearance');
    expect(second.page('welcome').hasAttribute('hidden')).toBe(true);
  });

  it('a new boot (latch reset) lands on Get started again while the tour is still incomplete', async () => {
    const first = await open();
    await waitFor(() => expect(first.current()).toBe('Get started'));
    cleanup();
    resetSettingsLandingForTests();
    const second = await open();
    await waitFor(() => expect(second.current()).toBe('Get started'));
  });

  it('showing Settings after completion does not move the user off their page', async () => {
    install({ seed: { onboarding: { completedVersion: 1 } } });
    const { navButton, current } = await open();
    await fireEvent.click(navButton('Shortcuts'));
    shown();
    await settle();
    expect(current()).toBe('Shortcuts');
  });
});

describe('tour', () => {
  it('starts on step 1 with an announced indicator and no Finish or Back', async () => {
    const { page } = await open();
    const region = tour(page('welcome'));
    expect(stepHeading(page('welcome'))).toEqual([STEPS[0]]);
    const status = within(region).getByRole('status');
    expect(status.getAttribute('aria-live') ?? 'polite').toBe('polite');
    expect(status.textContent).toMatch(/Step 1 of 7/);
    expect((within(region).getByRole('button', { name: 'Back' }) as HTMLButtonElement).disabled).toBe(true);
    expect(within(region).queryByRole('button', { name: 'Finish' })).toBeNull();
    expect(within(region).getByRole('button', { name: 'Skip tour' })).toBeTruthy();
  });

  it('Next and Back walk the seven steps in order and update the indicator', async () => {
    const { page } = await open();
    const region = tour(page('welcome'));
    for (let index = 1; index < STEPS.length; index += 1) {
      await fireEvent.click(within(region).getByRole('button', { name: 'Next' }));
      expect(stepHeading(page('welcome'))).toEqual([STEPS[index]]);
      expect(stepStatus(page('welcome'))).toMatch(new RegExp(`Step ${index + 1} of 7`));
    }
    await fireEvent.click(within(region).getByRole('button', { name: 'Back' }));
    expect(stepHeading(page('welcome'))).toEqual([STEPS[5]]);
    expect(stepStatus(page('welcome'))).toMatch(/Step 6 of 7/);
    await fireEvent.click(within(region).getByRole('button', { name: 'Back' }));
    await fireEvent.click(within(region).getByRole('button', { name: 'Back' }));
    await fireEvent.click(within(region).getByRole('button', { name: 'Back' }));
    await fireEvent.click(within(region).getByRole('button', { name: 'Back' }));
    await fireEvent.click(within(region).getByRole('button', { name: 'Back' }));
    expect(stepHeading(page('welcome'))).toEqual([STEPS[0]]);
    expect((within(region).getByRole('button', { name: 'Back' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('the last step swaps Next for Finish', async () => {
    const { page } = await open();
    const region = tour(page('welcome'));
    for (let index = 1; index < STEPS.length; index += 1) await fireEvent.click(within(region).getByRole('button', { name: 'Next' }));
    expect(within(region).queryByRole('button', { name: 'Next' })).toBeNull();
    expect(within(region).getByRole('button', { name: 'Finish' })).toBeTruthy();
  });

  it('is operable by keyboard alone and focus never falls to the body', async () => {
    const user = userEvent.setup();
    const { page } = await open();
    const region = tour(page('welcome'));
    within(region).getByRole('button', { name: 'Next' }).focus();
    for (let index = 1; index < STEPS.length; index += 1) {
      await user.keyboard('{Enter}');
      expect(stepHeading(page('welcome'))).toEqual([STEPS[index]]);
      expect(region.contains(document.activeElement), `step ${index + 1}`).toBe(true);
    }
    // Next is gone on the last step: focus moved to Finish.
    expect(document.activeElement).toBe(within(region).getByRole('button', { name: 'Finish' }));
    await user.keyboard(' ');
    await waitFor(() => expect(prefs().onboarding?.completedVersion).toBe(ONBOARDING_VERSION));
    await user.tab({ shift: true });
    expect(document.activeElement).not.toBe(document.body);
  });

  it('Back by keyboard works and Space activates buttons', async () => {
    const user = userEvent.setup();
    const { page } = await open();
    const region = tour(page('welcome'));
    within(region).getByRole('button', { name: 'Next' }).focus();
    await user.keyboard(' ');
    expect(stepHeading(page('welcome'))).toEqual([STEPS[1]]);
    within(region).getByRole('button', { name: 'Back' }).focus();
    await user.keyboard('{Enter}');
    expect(stepHeading(page('welcome'))).toEqual([STEPS[0]]);
  });
});

describe('completion persistence', () => {
  it('Skip tour saves completedVersion = ONBOARDING_VERSION once and keeps the other preferences', async () => {
    install({ seed: { fontId: 'inter' } });
    const { page } = await open();
    const before = h.ui!.saves();
    await fireEvent.click(within(tour(page('welcome'))).getByRole('button', { name: 'Skip tour' }));
    await waitFor(() => expect(prefs().onboarding?.completedVersion).toBe(ONBOARDING_VERSION));
    expect(prefs().fontId).toBe('inter');
    expect(h.ui!.saves() - before).toBe(1);
    expect(h.calls('hide_settings_panel')).toHaveLength(0);
  });

  it('Finish after the last step saves completion', async () => {
    const { page } = await open();
    const region = tour(page('welcome'));
    for (let index = 1; index < STEPS.length; index += 1) await fireEvent.click(within(region).getByRole('button', { name: 'Next' }));
    expect(prefs().onboarding?.completedVersion ?? null).toBeNull();
    await fireEvent.click(within(region).getByRole('button', { name: 'Finish' }));
    await waitFor(() => expect(prefs().onboarding?.completedVersion).toBe(ONBOARDING_VERSION));
  });

  it('walking Next without Finish or Skip never completes the tour', async () => {
    const { page } = await open();
    const region = tour(page('welcome'));
    for (let index = 1; index < STEPS.length; index += 1) await fireEvent.click(within(region).getByRole('button', { name: 'Next' }));
    await settle();
    expect(h.ui!.saves()).toBe(0);
  });

  it('a failed save does not crash the page and the tour can be finished again', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    const { page } = await open();
    h.ui!.failNextSave(new Error('disk full'));
    await fireEvent.click(within(tour(page('welcome'))).getByRole('button', { name: 'Skip tour' }));
    await settle();
    expect(prefs().onboarding?.completedVersion ?? null).toBeNull();
    expect(within(page('welcome')).getByRole('heading', { level: 2, name: 'Get started' })).toBeTruthy();
    await fireEvent.click(within(tour(page('welcome'))).getByRole('button', { name: 'Skip tour' }));
    await waitFor(() => expect(prefs().onboarding?.completedVersion).toBe(ONBOARDING_VERSION));
    errors.mockRestore();
  });
});

describe('hotkey cheat sheet', () => {
  const sheet = (page: HTMLElement) => within(page).getByRole('region', { name: 'Keyboard shortcuts cheat sheet' });
  const mine = (page: HTMLElement) => within(sheet(page)).getByRole('table', { name: 'Your shortcuts' });
  const rowsOf = (table: HTMLElement) => within(table).getAllByRole('row').filter((row) => within(row).queryAllByRole('columnheader').length === 0)
    .map((row) => within(row).getAllByRole('cell').map((cell) => cell.textContent!.trim()));
  const rowFor = (table: HTMLElement, action: string) => rowsOf(table).find((cells) => cells[0] === action)!;

  it('lists the eight standard actions in order with their default bindings', async () => {
    const { page } = await open();
    const table = mine(page('welcome'));
    expect(within(table).getAllByRole('columnheader').map((header) => header.textContent!.trim())).toEqual(['Action', 'Shortcut', 'Status']);
    const rows = rowsOf(table);
    expect(rows.slice(0, 8).map((cells) => cells[0])).toEqual(['Search', 'Terminal', 'Stack Browser', 'Speech transcription', 'Screen snipping', 'Process Manager', 'Settings', 'Quick Commands']);
    expect(rows.slice(0, 8).map((cells) => cells[1])).toEqual(['Ctrl+Space', 'Alt+Backquote', 'Alt+1', 'Ctrl+D', 'Alt+S', 'Alt+P', 'Alt+O', 'Alt+Q']);
    for (const cells of rows.slice(0, 8)) expect(cells[2], cells[0]).not.toMatch(/inactive|error/i);
  });

  it('shows the live (rebound) binding, never the default', async () => {
    install({ configure: (harness) => { harness.committed.hotkeys = { ...harness.committed.hotkeys, search: 'Alt+X' }; } });
    const { page } = await open();
    const row = rowFor(mine(page('welcome')), 'Search');
    expect(row[1]).toContain('Alt+X');
    expect(row[1]).not.toContain('Ctrl+Space');
  });

  it('follows a rebinding made while the page is open', async () => {
    const { page } = await open();
    expect(rowFor(mine(page('welcome')), 'Terminal')[1]).toContain('Alt+Backquote');
    h.committed.hotkeys = { ...h.committed.hotkeys, terminal: 'Alt+T' };
    h.feed.publish('settings', null);
    await waitFor(() => expect(rowFor(mine(page('welcome')), 'Terminal')[1]).toContain('Alt+T'));
    expect(rowFor(mine(page('welcome')), 'Terminal')[1]).not.toContain('Backquote');
  });

  it('shows an unbound action as not set', async () => {
    install({ configure: (harness) => { harness.committed.hotkeys = { ...harness.committed.hotkeys, snipping: '' }; } });
    const { page } = await open();
    const row = rowFor(mine(page('welcome')), 'Screen snipping');
    expect(row[1]).toMatch(/not set/i);
    expect(row[1]).not.toContain('Alt+S');
  });

  it('shows an inactive registration as inactive with its reason', async () => {
    const { page } = await open();
    const base = tauriMocks().invoke.getMockImplementation()!;
    tauriMocks().invoke.mockImplementation(async (command: string, args?: any) => {
      if (command !== 'get_standard_hotkey_status') return base(command, args);
      const status: any = await base(command, args);
      return { ...status, bindings: status.bindings.map((binding: any) => binding.action === 'terminal' ? { ...binding, active: false, state: 'inactive', reason: 'Another app already uses this shortcut' } : binding) };
    });
    h.committed.hotkeys = { ...h.committed.hotkeys, stackBrowser: 'Alt+2' };
    h.feed.publish('settings', null); // a settings change makes the page re-read the registration status
    await waitFor(() => expect(rowFor(mine(page('welcome')), 'Stack Browser')[1]).toContain('Alt+2'));
    await waitFor(() => expect(rowFor(mine(page('welcome')), 'Terminal')[2]).toMatch(/inactive/i));
    expect(rowFor(mine(page('welcome')), 'Terminal')[2]).toContain('Another app already uses this shortcut');
    expect(rowFor(mine(page('welcome')), 'Search')[2]).not.toMatch(/inactive/i);
  });

  it('lists custom hotkeys with their action label', async () => {
    install({ configure: (harness) => { harness.committed.customHotkeys = [{ id: 'c1', binding: 'Alt+Shift+T', action: 'toggleTerminal', target: null }] as any; } });
    const { page } = await open();
    const row = rowsOf(mine(page('welcome'))).find((cells) => cells[1].includes('Alt+Shift+T'))!;
    expect(row).toBeTruthy();
    expect(row[0]).toContain('Open Terminal');
  });

  it('lists no custom rows when there are none', async () => {
    const { page } = await open();
    expect(rowsOf(mine(page('welcome')))).toHaveLength(8);
  });

  it('lists the fixed in-shell chords in a second table', async () => {
    const { page } = await open();
    const table = within(sheet(page('welcome'))).getByRole('table', { name: 'Built-in shortcuts' });
    const text = table.textContent!;
    expect(text).toContain('Ctrl+K');
    expect(text).toMatch(/Alt\+Shift\+Arrow/);
    expect(text).toContain('Ctrl+F');
    expect(text).toContain('/');
  });
});

describe('Set up speech', () => {
  it('selects the Speech page', async () => {
    const { page, current } = await open();
    await fireEvent.click(within(page('welcome')).getByRole('button', { name: 'Set up speech' }));
    expect(current()).toMatch(/^Speech/); // the nav item also carries the speech status badge
    expect(page('speech').hasAttribute('hidden')).toBe(false);
    expect(page('welcome').hasAttribute('hidden')).toBe(true);
  });
});

describe('search entries', () => {
  const entry = (id: string) => SETTINGS_REGISTRY.find((item) => item.id === id)!;

  it('registers the cheat sheet and the replay entries on the welcome page', () => {
    expect(entry('welcome.cheat-sheet')).toMatchObject({ page: 'welcome', label: 'Keyboard shortcuts cheat sheet' });
    expect(entry('welcome.replay-tour')).toMatchObject({ page: 'welcome', label: 'Replay the tour' });
    expect(searchSettings('cheat sheet')[0].entry.id).toBe('welcome.cheat-sheet');
    expect(searchSettings('replay the tour')[0].entry.id).toBe('welcome.replay-tour');
    expect(searchSettings('keyboard shortcuts').map((result) => result.entry.id)).toContain('welcome.cheat-sheet');
  });

  it('both entries render a data-setting-id element inside the welcome page', async () => {
    const { page } = await open();
    for (const id of ['welcome.cheat-sheet', 'welcome.replay-tour']) {
      const row = page('welcome').querySelector(`[data-setting-id="${id}"]`);
      expect(row, id).toBeTruthy();
    }
  });

  async function jump(label: string, query: string) {
    const mounted = await open();
    const search = mounted.view.getByRole('searchbox', { name: 'Search settings' }) as HTMLInputElement;
    await userEvent.setup().type(search, query);
    const list = await mounted.view.findByRole('listbox', { name: 'Settings results' });
    await fireEvent.click(within(list).getAllByRole('option').find((option) => option.textContent!.includes(label))!);
    return mounted;
  }

  it('"Keyboard shortcuts cheat sheet" jumps to Get started', async () => {
    install({ seed: { onboarding: { completedVersion: 1 } } });
    const { current, page } = await jump('Keyboard shortcuts cheat sheet', 'cheat sheet');
    await waitFor(() => expect(current()).toBe('Get started'));
    expect(page('welcome').hasAttribute('hidden')).toBe(false);
  });

  it('"Replay the tour" resets the stepper to step 1 and does not clear completion', async () => {
    install({ seed: { onboarding: { completedVersion: 1 } } });
    const mounted = await open();
    await fireEvent.click(mounted.navButton('Get started'));
    const region = tour(mounted.page('welcome'));
    for (let index = 0; index < 3; index += 1) await fireEvent.click(within(region).getByRole('button', { name: 'Next' }));
    expect(stepStatus(mounted.page('welcome'))).toMatch(/Step 4 of 7/);
    await fireEvent.click(mounted.navButton('Advanced'));

    const search = mounted.view.getByRole('searchbox', { name: 'Search settings' }) as HTMLInputElement;
    await userEvent.setup().type(search, 'replay the tour');
    const list = await mounted.view.findByRole('listbox', { name: 'Settings results' });
    await fireEvent.click(within(list).getAllByRole('option').find((option) => option.textContent!.includes('Replay the tour'))!);
    await waitFor(() => expect(mounted.current()).toBe('Get started'));
    expect(stepStatus(mounted.page('welcome'))).toMatch(/Step 1 of 7/);
    expect(stepHeading(mounted.page('welcome'))).toEqual([STEPS[0]]);
    await settle();
    expect(prefs().onboarding?.completedVersion).toBe(ONBOARDING_VERSION);
    expect(h.ui!.saves()).toBe(0);
  });
});
