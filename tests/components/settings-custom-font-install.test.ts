// SEC-09 RED component tests: Settings "Install font" downloads the font once into local storage through the
// Settings-only `install_custom_font({ cssUrl })` command (-> { id, cssHref }) and saves the preference only after it
// resolves. On mount, saved custom fonts are (re)installed once, best effort. Only the native boundary is mocked.
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { defaultShellSettings } from '../../src/lib/settings';
import { IDLE_UPDATER, MISSING_SPEECH_MODEL } from '../support/settingsFeed';
import { createUiStateIpc, type UiStateIpc } from '../support/uiStateIpc';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: (name: string, handler: unknown) => tauriMocks().listen(name, handler, { target: { kind: 'WebviewWindow', label: 'settings-panel' } }) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

const ROBOTO = { link: 'https://fonts.google.com/specimen/Roboto', cssUrl: 'https://fonts.googleapis.com/css2?family=Roboto&display=swap', id: '93a233db91c2986fb211e8cca4718899' };
const OPEN_SANS = { cssUrl: 'https://fonts.googleapis.com/css2?family=Open%2BSans&display=swap', id: 'a053fea4d0bf6fca7e2efa2ba96e09d1' };
const hrefFor = (id: string) => `http://font.localhost/${id}/font.css`;
const savedFont = (label: string, cssUrl: string, id: string) => ({ id: `google-font:${id.slice(0, 6)}`, label, cssUrl, stack: `'${label}', sans-serif` });

type Install = { cssUrl: string; resolve: (value: unknown) => void; reject: (error: unknown) => void };
let rust: UiStateIpc;
let installs: Install[];
let installMode: 'auto' | 'manual' | 'fail';
let failFor: Set<string>;

function installCalls() {
  return tauriMocks().invoke.mock.calls.filter(([command]) => command === 'install_custom_font');
}

beforeEach(() => {
  localStorage.clear();
  document.head.querySelectorAll('link[data-jasonshell-custom-google-font]').forEach((link) => link.remove());
  installs = [];
  installMode = 'auto';
  failFor = new Set();
  tauriMocks().listen.mockResolvedValue(vi.fn());
  tauriMocks().invoke.mockReset();
  rust = createUiStateIpc(undefined, 'settings-panel');
  // A completed first-run tour: an empty ui-state document would open Settings on Get started (PRD-55).
  rust.seed('preferences', { onboarding: { completedVersion: 1 } });
  rust.feed.publish('settings', structuredClone(defaultShellSettings()));
  rust.feed.publish('speech-model', { ...MISSING_SPEECH_MODEL });
  rust.feed.publish('updater', { ...IDLE_UPDATER });
  tauriMocks().invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (rust.handlers[command]) return rust.handlers[command](args ?? {});
    if (command === 'install_custom_font') {
      const cssUrl = String(args?.cssUrl);
      const id = cssUrl === ROBOTO.cssUrl ? ROBOTO.id : OPEN_SANS.id;
      if (failFor.has(cssUrl)) throw new Error(`could not download ${cssUrl.includes('Roboto') ? 'Roboto' : 'font'}`);
      if (installMode === 'fail') throw new Error('Font download failed: network unreachable');
      if (installMode === 'manual') {
        return new Promise((resolve, reject) => installs.push({ cssUrl, resolve: () => resolve({ id, cssHref: hrefFor(id) }), reject }));
      }
      return { id, cssHref: hrefFor(id) };
    }
    if (command === 'get_standard_hotkey_status') return { revision: 1, bindings: [] };
    if (command === 'get_backdrop_status') return { active: 'acrylic', reason: null };
    return null;
  });
});

const savedPreferences = () => rust.value<{ customFonts?: { cssUrl: string }[]; fontId?: string }>('preferences');
const linkInput = () => screen.findByLabelText('Install Google Font') as Promise<HTMLInputElement>;

async function typeLinkAndInstall(link: string) {
  const user = userEvent.setup();
  const input = await linkInput();
  await fireEvent.input(input, { target: { value: link } });
  await user.click(screen.getByRole('button', { name: 'Install font' }));
}

describe('Settings Install font (local download)', () => {
  it('calls install_custom_font with the normalized css2 URL, then saves and applies the font', async () => {
    render(SettingsPanelSurface);
    await typeLinkAndInstall(ROBOTO.link);
    await waitFor(() => expect(installCalls()).toHaveLength(1));
    expect(installCalls()[0][1]).toEqual({ cssUrl: ROBOTO.cssUrl });
    await waitFor(() => expect(savedPreferences()?.customFonts?.[0]?.cssUrl).toBe(ROBOTO.cssUrl));
    expect(savedPreferences()?.fontId).toMatch(/^google-font:/);
    await waitFor(() => expect(document.body.textContent).toContain('Installed and applied Roboto.'));
  });

  it('saves nothing while the install is still running', async () => {
    installMode = 'manual';
    render(SettingsPanelSurface);
    await typeLinkAndInstall(ROBOTO.link);
    await waitFor(() => expect(installs).toHaveLength(1));
    await new Promise((resolve) => setTimeout(resolve, 40));
    expect(savedPreferences()?.customFonts ?? []).toEqual([]);
    expect(document.body.textContent).not.toContain('Installed and applied');
    installs[0].resolve(undefined);
    await waitFor(() => expect(savedPreferences()?.customFonts?.[0]?.cssUrl).toBe(ROBOTO.cssUrl));
  });

  it('a rejected install shows the error, saves nothing and adds no stylesheet', async () => {
    installMode = 'fail';
    render(SettingsPanelSurface);
    await typeLinkAndInstall(ROBOTO.link);
    const alert = await screen.findByRole('alert');
    expect(alert.textContent).toContain('Font download failed: network unreachable');
    expect(document.body.textContent).not.toContain('Installed and applied');
    expect(savedPreferences()?.customFonts ?? []).toEqual([]);
    expect(document.head.querySelectorAll('link[data-jasonshell-custom-google-font]')).toHaveLength(0);
  });

  it('an invalid link is rejected locally without calling the command', async () => {
    render(SettingsPanelSurface);
    await typeLinkAndInstall('https://fonts.googleapis.com/css2?family=Roboto');
    expect((await screen.findByRole('alert')).textContent).toMatch(/fonts\.google\.com/);
    expect(installCalls()).toHaveLength(0);
    expect(savedPreferences()?.customFonts ?? []).toEqual([]);
  });

  it('the stylesheet added for an installed font is the local font.css, never a Google URL', async () => {
    render(SettingsPanelSurface);
    await typeLinkAndInstall(ROBOTO.link);
    await waitFor(() => expect(document.head.querySelectorAll('link[data-jasonshell-custom-google-font]')).toHaveLength(1));
    const link = document.head.querySelector<HTMLLinkElement>('link[data-jasonshell-custom-google-font]')!;
    expect(link.getAttribute('href')).toBe(hrefFor(ROBOTO.id));
    expect(document.head.innerHTML).not.toMatch(/googleapis|gstatic/);
  });
});

describe('Settings mount: saved custom fonts are installed locally once', () => {
  const seed = (fonts: ReturnType<typeof savedFont>[]) => rust.seed('preferences', { customFonts: fonts, fontId: fonts[0]?.id ?? 'shell-default' });

  it('installs each saved font once through the same command, with its normalized cssUrl', async () => {
    seed([savedFont('Roboto', ROBOTO.cssUrl, ROBOTO.id), savedFont('Open Sans', OPEN_SANS.cssUrl, OPEN_SANS.id)]);
    render(SettingsPanelSurface);
    await waitFor(() => expect(installCalls()).toHaveLength(2));
    expect(installCalls().map(([, args]) => (args as { cssUrl: string }).cssUrl).sort()).toEqual([OPEN_SANS.cssUrl, ROBOTO.cssUrl].sort());
    await new Promise((resolve) => setTimeout(resolve, 60));
    expect(installCalls()).toHaveLength(2);
  });

  it('does not call the command when no custom font is saved', async () => {
    render(SettingsPanelSurface);
    await linkInput();
    await new Promise((resolve) => setTimeout(resolve, 60));
    expect(installCalls()).toHaveLength(0);
  });

  it('a later preference change does not re-run the mount-time install', async () => {
    seed([savedFont('Roboto', ROBOTO.cssUrl, ROBOTO.id)]);
    render(SettingsPanelSurface);
    await waitFor(() => expect(installCalls()).toHaveLength(1));
    const compact = await screen.findByRole('checkbox', { name: /compact/i }).catch(() => null);
    if (compact) await userEvent.setup().click(compact);
    await new Promise((resolve) => setTimeout(resolve, 60));
    expect(installCalls()).toHaveLength(1);
  });

  it('a failed mount-time install is reported in the font error line, keeps the preference, and is not retried', async () => {
    failFor.add(ROBOTO.cssUrl);
    seed([savedFont('Roboto', ROBOTO.cssUrl, ROBOTO.id)]);
    render(SettingsPanelSurface);
    await waitFor(() => expect(document.body.textContent).toContain('could not download Roboto'));
    expect(savedPreferences()?.customFonts?.map((font) => font.cssUrl)).toEqual([ROBOTO.cssUrl]);
    await new Promise((resolve) => setTimeout(resolve, 120));
    expect(installCalls()).toHaveLength(1);
  });

  it('one failing font does not stop the others from installing', async () => {
    failFor.add(ROBOTO.cssUrl);
    seed([savedFont('Roboto', ROBOTO.cssUrl, ROBOTO.id), savedFont('Open Sans', OPEN_SANS.cssUrl, OPEN_SANS.id)]);
    render(SettingsPanelSurface);
    await waitFor(() => expect(installCalls()).toHaveLength(2));
    await waitFor(() => expect(document.body.textContent).toContain('could not download Roboto'));
  });
});

describe('Settings mount: a font saved before local storage', () => {
  it('reloads its already failed stylesheet link once the mount-time install finished', async () => {
    const link = document.createElement('link');
    link.rel = 'stylesheet';
    link.href = hrefFor(ROBOTO.id);
    link.setAttribute('data-jasonshell-custom-google-font', hrefFor(ROBOTO.id));
    document.head.appendChild(link);
    rust.seed('preferences', { customFonts: [savedFont('Roboto', ROBOTO.cssUrl, ROBOTO.id)], fontId: 'google-font:93a233' });
    render(SettingsPanelSurface);
    await waitFor(() => expect(link.getAttribute('href')).toMatch(new RegExp(`^${hrefFor(ROBOTO.id).replaceAll('.', '[.]')}[?]r=[0-9]+$`)));
    expect(document.head.querySelectorAll('link[data-jasonshell-custom-google-font]')).toHaveLength(1);
  });
});
