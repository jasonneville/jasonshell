import { fireEvent, render, waitFor, within } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { defaultShellSettings } from '../../src/lib/settings';
import { persistCustomTheme } from '../../src/lib/themePersistence';
import { uiState } from '../../src/lib/uiState';
import { tauriMocks } from './setup';
import { createMockEvents } from '../support/mockIpc';
import { createUiStateIpc, type UiStateIpc } from '../support/uiStateIpc';
import { IDLE_UPDATER, MISSING_SPEECH_MODEL } from '../support/settingsFeed';

vi.mock('@tauri-apps/api/webviewWindow',()=>({getCurrentWebviewWindow:()=>({label:'settings-panel',listen:tauriMocks().listen})}));
vi.mock('@tauri-apps/api/window',()=>({getCurrentWindow:()=>({label:'settings-panel',listen:tauriMocks().listen})}));

// Exercise production Settings/editor modules, not a mocked theme store or editor.
// Multi-document appearance/transport is owned by the browser fixture.
const key = 'jasonshell.themes.v1';
// The first-paint cache (localStorage) mirrors what Rust confirmed; Rust (`ui`) is the authority.
let ui: UiStateIpc;
beforeEach(() => {
  let registrations=0;
  localStorage.clear();
  document.documentElement.removeAttribute('data-theme');
  document.documentElement.removeAttribute('style');
  // jsdom does not implement rasterization. This suite tests interaction/state;
  // browser fixtures, not this inert context, establish resolved paint/contrast.
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  const tauri = tauriMocks();
  const events = createMockEvents();
  ui = createUiStateIpc(events, 'settings-panel');
  // A completed first-run tour: an empty ui-state document would open Settings on Get started (PRD-55).
  ui.seed('preferences', { onboarding: { completedVersion: 1 } });
  // Rust owns settings, speech model and updater; Settings follows them on the state feed (beside `ui-state`).
  ui.feed.publish('settings', defaultShellSettings());
  ui.feed.publish('speech-model', { ...MISSING_SPEECH_MODEL });
  ui.feed.publish('updater', { ...IDLE_UPDATER });
  tauri.listen.mockImplementation(events.listen);
  tauri.invoke.mockImplementation((command: string, args?: any) => {
    if (command in ui.handlers) { try { return Promise.resolve(ui.handlers[command](args)); } catch (error) { return Promise.reject(error); } }
    if (command === 'get_standard_hotkey_status') return Promise.resolve({ revision: 1, bindings: [] });
    if (command === 'list_search_plugins') return Promise.resolve({ plugins: [], loadErrors: [] });
    if (command === 'get_shell_shutdown_status') return Promise.resolve({attemptId:'',state:'blocked',phase:'running',canCancel:false,blockers:[],failedSteps:[],completedSteps:[]});
    if (command === 'register_shell_exit_participant') return Promise.resolve({registrationId:(++registrations).toString(16).padStart(32,'0')});
    if (command === 'update_shell_exit_participant' || command === 'unregister_shell_exit_participant') return Promise.resolve();
    if (command === 'hide_settings_panel') return Promise.resolve();
    throw new Error(`Unexpected theme-editor IPC: ${command}`);
  });
});

async function openCopy() {
  const view = render(SettingsPanelSurface);
  await fireEvent.click(view.getByRole('button', { name: 'Create copy', }));
  await view.findByRole('textbox', { name: 'Theme name', });
  return view;
}
const accentValue = () => document.documentElement.style.getPropertyValue('--js-custom-color-accent').trim();
const HIGHLIGHT = /^(?:#ff00ff|#00ff66|rgb\(255,\s*0,\s*255\)|rgb\(0,\s*255,\s*102\))/i;
const usageMap = (view: { getByRole(role: string, options?: object): HTMLElement }) => view.getByRole('img', { name: /theme usage map|where.*used/i });
const regionIds = (map: HTMLElement) => [...map.querySelectorAll('[data-region]')].map((node) => node.getAttribute('data-region')!);
const spotlit = (map: HTMLElement) => [...map.querySelectorAll('[data-region]')].filter((node) => node.hasAttribute('data-spotlit') || node.classList.contains('spotlit'));

describe('theme editor Locate and usage map', () => {
  it('every core and advanced field row has a Locate button named after its label', async () => {
    const view = await openCopy();
    for (const label of ['Background', 'Surface', 'Raised surface', 'Text', 'Muted text', 'Accent', 'Border']) {
      expect(view.getByRole('button', { name: `Locate ${label}` })).toBeTruthy();
    }
    const fields = document.querySelectorAll('.theme-color-field');
    expect(fields.length).toBeGreaterThan(7);
    for (const field of fields) {
      const label = field.querySelector('strong')!.textContent!.trim();
      expect(within(field as HTMLElement).getByRole('button', { name: `Locate ${label}`, hidden: true }), label).toBeTruthy();
    }
  });

  it('clicking Locate Accent pulses the highlight in the applied theme, marks the button pressed, then restores the draft', async () => {
    const view = await openCopy();
    await fireEvent.input(view.getByRole('textbox', { name: 'Accent hex' }), { target: { value: '#123456' } });
    const real = accentValue();
    expect(real).toMatch(/123456/i);
    const locate = view.getByRole('button', { name: 'Locate Accent' });
    expect(locate.getAttribute('aria-pressed')).toBe('false');
    await fireEvent.click(locate);
    await waitFor(() => expect(accentValue()).toMatch(HIGHLIGHT));
    expect(locate.getAttribute('aria-pressed')).toBe('true');
    expect((view.getByRole('textbox', { name: 'Accent hex' }) as HTMLInputElement).value.toLowerCase()).toBe('#123456');
    await waitFor(() => expect(accentValue()).toBe(real), { timeout: 6000 });
    await waitFor(() => expect(locate.getAttribute('aria-pressed')).toBe('false'));
  });

  it('Locate on a second field moves the highlight and does not mark the first pressed', async () => {
    const view = await openCopy();
    const accent = view.getByRole('button', { name: 'Locate Accent' });
    const text = view.getByRole('button', { name: 'Locate Text' });
    await fireEvent.click(accent);
    await fireEvent.click(text);
    expect(accent.getAttribute('aria-pressed')).toBe('false');
    expect(text.getAttribute('aria-pressed')).toBe('true');
  });

  it('Cancel mid-flash leaves no highlight behind', async () => {
    const view = await openCopy();
    await fireEvent.click(view.getByRole('button', { name: 'Locate Accent' }));
    await waitFor(() => expect(accentValue()).toMatch(HIGHLIGHT));
    await fireEvent.click(within(view.getByRole('region', { name: 'Custom theme editor' })).getByRole('button', { name: 'Cancel' }));
    await waitFor(() => expect(view.queryByRole('textbox', { name: 'Theme name' })).toBeNull());
    expect(accentValue()).not.toMatch(HIGHLIGHT);
  });

  it('usage map is a labelled image with schematic regions, colored from the draft palette', async () => {
    const view = await openCopy();
    const map = usageMap(view);
    expect(regionIds(map).length).toBeGreaterThan(5);
    await fireEvent.input(view.getByRole('textbox', { name: 'Accent hex' }), { target: { value: '#123456' } });
    await waitFor(() => {
      const styles: string[] = [];
      for (let node: HTMLElement | null = map; node && node.getAttribute('data-js-theme-scope') === null; node = node.parentElement) {
        styles.push(node.getAttribute('style') ?? '', ...[...node.querySelectorAll<HTMLElement>('[style]')].map((child) => child.getAttribute('style')!));
        if (node.tagName === 'SECTION') break;
      }
      expect(styles.join(';')).toMatch(/123456|rgb\(18,\s*52,\s*86\)/i);
    });
  });

  it('focusing a color field spotlights its regions and announces "Used in" in a polite live region', async () => {
    const view = await openCopy();
    const map = usageMap(view);
    expect(spotlit(map)).toHaveLength(0);
    await fireEvent.focusIn(view.getByRole('textbox', { name: 'Accent hex' }));
    await waitFor(() => expect(spotlit(map).length).toBeGreaterThan(0));
    const live = document.querySelector('[aria-live="polite"], [role="status"]') as HTMLElement;
    const region = [...document.querySelectorAll<HTMLElement>('[aria-live="polite"], [role="status"]')].find((node) => /Used in/i.test(node.textContent ?? ''));
    expect(region, `live region (${live?.textContent})`).toBeTruthy();
    expect(region!.textContent).toMatch(/accent/i);
    await fireEvent.focusIn(view.getByRole('textbox', { name: 'Border hex' }));
    await waitFor(() => expect(region!.textContent).toMatch(/border/i));
  });

  it('every region id referenced by token usage exists in the rendered map', async () => {
    const { THEME_PALETTE_TOKENS } = await import('../../src/lib/themePalette');
    const { getThemeTokenUsage } = await import(/* @vite-ignore */ ['../../src/lib', 'themeTokenUsage'].join('/'));
    const view = await openCopy();
    const ids = new Set(regionIds(usageMap(view)));
    for (const token of THEME_PALETTE_TOKENS) {
      const usage = getThemeTokenUsage(token);
      expect(usage.summary.trim().length, token).toBeGreaterThan(0);
      for (const region of usage.regions) expect(ids.has(region), `${token} -> ${region}`).toBe(true);
    }
  });

  it('a second click on the pressed Locate stops the flash and restores the applied theme immediately', async () => {
    const view = await openCopy();
    await fireEvent.input(view.getByRole('textbox', { name: 'Accent hex' }), { target: { value: '#123456' } });
    const real = accentValue();
    const locate = view.getByRole('button', { name: 'Locate Accent' });
    await fireEvent.click(locate);
    await waitFor(() => expect(accentValue()).toMatch(HIGHLIGHT));
    expect(locate.getAttribute('aria-pressed')).toBe('true');
    await fireEvent.click(locate);
    expect(locate.getAttribute('aria-pressed')).toBe('false');
    expect(accentValue()).toBe(real);
  });

  it('prefers-reduced-motion: reduce makes the Locate highlight a solid magenta with no alternation', async () => {
    vi.stubGlobal('matchMedia', (media: string) => Object.assign(new EventTarget(), {
      matches: /prefers-reduced-motion:\s*reduce/.test(media), media, onchange: null,
      addListener() {}, removeListener() {}, dispatchEvent: EventTarget.prototype.dispatchEvent
    }));
    const view = await openCopy();
    await fireEvent.click(view.getByRole('button', { name: 'Locate Accent' }));
    const seen = new Set<string>();
    const deadline = Date.now() + 1000;
    while (Date.now() < deadline) { seen.add(accentValue()); await new Promise((resolve) => setTimeout(resolve, 25)); }
    expect([...seen].some((value) => /^(?:#ff00ff|rgb\(255,\s*0,\s*255\))/i.test(value))).toBe(true);
    expect([...seen].some((value) => /^(?:#00ff66|rgb\(0,\s*255,\s*102\))/i.test(value))).toBe(false);
  });

  it('spotlight clears when focus leaves the color field', async () => {
    const view = await openCopy();
    const map = usageMap(view);
    const accent = view.getByRole('textbox', { name: 'Accent hex' });
    await fireEvent.focusIn(accent);
    await waitFor(() => expect(spotlit(map).length).toBeGreaterThan(0));
    const name = view.getByRole('textbox', { name: 'Theme name' });
    await fireEvent.focusOut(accent, { relatedTarget: name });
    await fireEvent.focusIn(name);
    await waitFor(() => expect(spotlit(map)).toHaveLength(0));
  });

  it('pointer hover spotlights a field without announcing it, and leaving falls back to the focused field', async () => {
    const { getThemeTokenUsage } = await import('../../src/lib/themeTokenUsage');
    const regionsOf = (token: string) => [...getThemeTokenUsage(token).regions].sort();
    const view = await openCopy();
    const map = usageMap(view);
    const litRegions = () => spotlit(map).map((node) => node.getAttribute('data-region')!).sort();
    const field = (label: string) => view.getByRole('group', { name: label });
    const announcements = () => [...document.querySelectorAll<HTMLElement>('[aria-live="polite"], [role="status"]')]
      .map((node) => node.textContent?.trim() ?? '').filter((text) => /Used in/i.test(text));
    expect(regionsOf('--js-color-border')).not.toEqual(regionsOf('--js-color-accent'));

    // Hover with nothing focused: regions light up, nothing is announced.
    await fireEvent.pointerEnter(field('Border'));
    expect(litRegions()).toEqual(regionsOf('--js-color-border'));
    expect(announcements()).toEqual([]);
    await fireEvent.pointerLeave(field('Border'));
    expect(litRegions()).toEqual([]);

    await fireEvent.focusIn(view.getByRole('textbox', { name: 'Accent hex' }));
    expect(litRegions()).toEqual(regionsOf('--js-color-accent'));
    const announced = announcements();
    expect(announced).toHaveLength(1);
    expect(announced[0]).toMatch(/accent/i);

    await fireEvent.pointerEnter(field('Border'));
    expect(litRegions()).toEqual(regionsOf('--js-color-border'));
    expect(announcements()).toEqual(announced);
    await fireEvent.pointerLeave(field('Border'));
    expect(litRegions()).toEqual(regionsOf('--js-color-accent'));
    expect(announcements()).toEqual(announced);
  });

  it('editing a color mid-flash ends the highlight at once and it never returns', async () => {
    const view = await openCopy();
    const locate = view.getByRole('button', { name: 'Locate Accent' });
    const hex = view.getByRole('textbox', { name: 'Accent hex' });
    vi.useFakeTimers();
    await fireEvent.click(locate);
    expect(accentValue()).toMatch(HIGHLIGHT);
    expect(locate.getAttribute('aria-pressed')).toBe('true');
    const firstFrame = accentValue();
    await vi.advanceTimersByTimeAsync(300);
    expect(accentValue(), 'the pulse is running on the fake clock').toMatch(HIGHLIGHT);
    expect(accentValue()).not.toBe(firstFrame);

    await fireEvent.input(hex, { target: { value: '#123456' } });
    expect(locate.getAttribute('aria-pressed')).toBe('false');
    const edited = accentValue();
    expect(edited).toMatch(/123456/i);
    // Past the original flash length, sampling between every 300ms frame.
    for (let elapsed = 0; elapsed < 6000; elapsed += 100) {
      await vi.advanceTimersByTimeAsync(100);
      expect(accentValue(), `${elapsed + 100}ms after the edit`).toBe(edited);
    }
    expect(locate.getAttribute('aria-pressed')).toBe('false');
  });
});
