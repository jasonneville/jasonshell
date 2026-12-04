// The Panel backdrop status line: every state native can report gets its own true sentence, a change that
// waits for a restart says so, and the line follows changes that announce nothing (the window stays opaque).
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import type { BackdropReason, BackdropStatus } from '../../src/ipc/bindings';
import { defaultShellSettings } from '../../src/lib/settings';
import { IDLE_UPDATER, MISSING_SPEECH_MODEL } from '../support/settingsFeed';
import { createUiStateIpc, type UiStateIpc } from '../support/uiStateIpc';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

const opaque = (reason: BackdropReason | null, appliesAfterRestart = false): BackdropStatus => ({ active: 'opaque', reason, appliesAfterRestart });
let status: BackdropStatus;
let reads: number;
let handlers: Map<string, ((event: { payload: unknown }) => void)[]>;
let rust: UiStateIpc;

beforeEach(() => {
  localStorage.clear();
  reads = 0;
  handlers = new Map();
  tauriMocks().listen.mockImplementation(async (name: string, handler: (event: { payload: unknown }) => void) => {
    handlers.set(name, [...(handlers.get(name) ?? []), handler]);
    return vi.fn();
  });
  rust = createUiStateIpc(undefined, 'settings-panel');
  // A completed first-run tour: an empty ui-state document would open Settings on Get started (PRD-55).
  rust.seed('preferences', { onboarding: { completedVersion: 1 } });
  rust.feed.publish('settings', structuredClone(defaultShellSettings()));
  rust.feed.publish('speech-model', { ...MISSING_SPEECH_MODEL });
  rust.feed.publish('updater', { ...IDLE_UPDATER });
  tauriMocks().invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (rust.handlers[command]) return rust.handlers[command](args ?? {});
    if (command === 'get_backdrop_status') { reads += 1; return status; }
    if (command === 'get_standard_hotkey_status') return { revision: 1, bindings: [] };
    return null;
  });
});

const line = () => screen.findByRole('status', { name: 'Panel backdrop status' });
const select = () => screen.findByRole('combobox', { name: 'Panel backdrop' });
const shows = (text: RegExp) => waitFor(() => expect(screen.getByRole('status', { name: 'Panel backdrop status' }).textContent).toMatch(text));

describe('a change that waits for a restart', () => {
  it('says it takes effect after JasonShell restarts and that this window is opaque until then', async () => {
    status = opaque(null, true);
    render(SettingsPanelSurface);
    const text = (await line()).textContent ?? '';
    expect(text).toMatch(/after JasonShell restarts/);
    expect(text).toMatch(/this window stays opaque until then/i);
    expect(text).not.toMatch(/acrylic|mica|blur/i);
  });

  it('is not claimed without appliesAfterRestart', async () => {
    status = opaque(null, false);
    render(SettingsPanelSurface);
    expect((await line()).textContent).toBe('The backdrop is not applied yet. This window is opaque.');
  });

  it('never hides the reason the window is opaque now', async () => {
    status = opaque('batterySaver', true);
    render(SettingsPanelSurface);
    expect((await line()).textContent).toMatch(/battery saver/);
  });

  it('choosing On reaches the restart text although no backdrop event is sent', async () => {
    status = opaque('userOff');
    render(SettingsPanelSurface);
    await line();
    await fireEvent.change(await select(), { target: { value: 'off' } });
    await waitFor(() => expect((rust.value('preferences') as { backdrop?: string } | null)?.backdrop).toBe('off'));
    await shows(/^Off\. Panels are opaque\.$/);

    await fireEvent.change(await select(), { target: { value: 'on' } });
    await shows(/Off until the new choice is applied/);
    status = opaque(null, true);
    await shows(/after JasonShell restarts/);
  });

  it('choosing Off again drops the restart text at once', async () => {
    status = opaque(null, true);
    render(SettingsPanelSurface);
    await line();
    await fireEvent.change(await select(), { target: { value: 'off' } });
    await shows(/^Off\. Panels are opaque\.$/);
  });
});

describe('every reason has its own true sentence', () => {
  // Keyed by the generated union: a new reason does not compile until it is listed here.
  const expected: Record<BackdropReason, RegExp> = {
    userOff: /^Off until the new choice is applied\.$/,
    osUnsupported: /Windows 11 22H2 or later.*Choose On/,
    transparencyOff: /Windows transparency effects are off/,
    highContrast: /high contrast is on/,
    batterySaver: /battery saver is on/,
    remoteSession: /remote session/,
    effectFailed: /could not apply the backdrop/
  };

  it.each(Object.entries(expected) as [BackdropReason, RegExp][])('%s', async (reason, text) => {
    status = opaque(reason);
    render(SettingsPanelSurface);
    const shown = (await line()).textContent ?? '';
    expect(shown).toMatch(text);
    expect(shown).not.toContain(reason);
    expect(shown).not.toMatch(/restart/i);
  });

  it('Reduce transparency is named instead of the Windows setting, which native reports the same way', async () => {
    status = opaque('transparencyOff');
    render(SettingsPanelSurface);
    await line();
    await fireEvent.click(screen.getByRole('button', { name: 'Reduce transparency' }));
    await shows(/because Reduce transparency is on/);
  });

  it('On with an unsupported Windows does not suggest choosing On', async () => {
    status = opaque('osUnsupported');
    render(SettingsPanelSurface);
    await line();
    await fireEvent.change(await select(), { target: { value: 'on' } });
    await shows(/This version of Windows has no panel backdrop/);
  });
});

describe('the line follows changes that announce nothing', () => {
  it.each([
    ['the window being shown again', () => { for (const handler of handlers.get('surface:shown') ?? []) handler({ payload: {} }); }],
    ['the window taking focus', () => { window.dispatchEvent(new Event('focus')); }],
    ['a backdrop event', () => { for (const handler of handlers.get('backdrop:changed') ?? []) handler({ payload: { active: 'opaque' } }); }]
  ])('%s', async (_name, trigger) => {
    status = opaque(null, true);
    render(SettingsPanelSurface);
    await line();
    await waitFor(() => expect(handlers.has('surface:shown') && handlers.has('backdrop:changed')).toBe(true));
    status = opaque('highContrast');
    trigger();
    await shows(/high contrast is on/);
  });

  it('stops reading when Settings unmounts', async () => {
    status = opaque(null, true);
    const view = render(SettingsPanelSurface);
    await line();
    const before = reads;
    view.unmount();
    window.dispatchEvent(new Event('focus'));
    await new Promise((resolve) => setTimeout(resolve, 450));
    expect(reads).toBe(before);
  });
});
