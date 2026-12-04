// Tier 3 item 6 (U) RED component tests: Appearance "Panel backdrop" setting (auto|on|off) and its truthful status line.
// Contract (item6-contract.md): Select labelled "Panel backdrop"; settings-only command `get_backdrop_status` returns
// { active, reason }; the status refreshes on the `backdrop:changed` event. Persistence goes through the UI-state preferences section.
import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { defaultShellSettings } from '../../src/lib/settings';
import { IDLE_UPDATER, MISSING_SPEECH_MODEL } from '../support/settingsFeed';
import { createUiStateIpc, type UiStateIpc } from '../support/uiStateIpc';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: (name: string, handler: unknown) => tauriMocks().listen(name, handler, { target: { kind: 'WebviewWindow', label: 'settings-panel' } }) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

type Status = { active: string; reason: string | null };
let status: Status;
let statusCalls: number;
let handlers: Map<string, (event: { payload: unknown }) => void>;
let rust: UiStateIpc;

beforeEach(() => {
  localStorage.clear();
  statusCalls = 0;
  status = { active: 'acrylic', reason: null };
  handlers = new Map();
  tauriMocks().listen.mockImplementation(async (name: string, handler: (event: { payload: unknown }) => void) => { handlers.set(name, handler); return vi.fn(); });
  // Rust owns settings, speech model, updater and the UI state; Settings follows them on the state feed.
  rust = createUiStateIpc(undefined, 'settings-panel');
  // A completed first-run tour: an empty ui-state document would open Settings on Get started (PRD-55).
  rust.seed('preferences', { onboarding: { completedVersion: 1 } });
  rust.feed.publish('settings', structuredClone(defaultShellSettings()));
  rust.feed.publish('speech-model', { ...MISSING_SPEECH_MODEL });
  rust.feed.publish('updater', { ...IDLE_UPDATER });
  tauriMocks().invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
    if (rust.handlers[command]) return rust.handlers[command](args ?? {});
    if (command === 'get_backdrop_status') { statusCalls += 1; return status; }
    if (command === 'get_standard_hotkey_status') return { revision: 1, bindings: [] };
    return null;
  });
});

const backdropSelect = () => screen.findByRole('combobox', { name: 'Panel backdrop' }) as Promise<HTMLSelectElement>;
const backdropStatus = () => screen.findByRole('status', { name: /panel backdrop/i });

describe('Appearance: panel backdrop', () => {
  it('offers Auto, On and Off, defaulting to Auto', async () => {
    render(SettingsPanelSurface);
    const select = await backdropSelect();
    expect(select.value).toBe('auto');
    expect([...select.options].map((option) => option.value)).toEqual(['auto', 'on', 'off']);
    const on = [...select.options].find((option) => option.value === 'on');
    expect(on?.textContent).toMatch(/experimental/i);
    expect(on?.textContent).toMatch(/windows 10/i);
  });

  it.each(['on', 'off'])('persists %s through the UI-state preferences section', async (value) => {
    render(SettingsPanelSurface);
    const select = await backdropSelect();
    await fireEvent.change(select, { target: { value } });
    await waitFor(() => expect((rust.value('preferences') as { backdrop?: string } | null)?.backdrop).toBe(value));
  });

  it.each([
    [{ active: 'acrylic', reason: null }, /acrylic/i],
    [{ active: 'mica', reason: null }, /mica/i],
    [{ active: 'blurFallback', reason: null }, /blur/i],
    [{ active: 'opaque', reason: 'osUnsupported' }, /windows 11|choose on/i],
    [{ active: 'opaque', reason: 'transparencyOff' }, /transparency effects/i],
    [{ active: 'opaque', reason: 'highContrast' }, /high contrast/i],
    [{ active: 'opaque', reason: 'batterySaver' }, /battery saver/i],
    [{ active: 'opaque', reason: 'remoteSession' }, /remote/i],
    [{ active: 'opaque', reason: 'userOff' }, /off/i],
    [{ active: 'opaque', reason: 'effectFailed' }, /could not|failed|unavailable/i]
  ] as [Status, RegExp][])('reports the real state truthfully: %j', async (next, expected) => {
    status = next;
    render(SettingsPanelSurface);
    expect((await backdropStatus()).textContent).toMatch(expected);
  });

  it('never claims a backdrop while opaque, and never shows a raw reason code', async () => {
    status = { active: 'opaque', reason: 'batterySaver' };
    render(SettingsPanelSurface);
    const text = (await backdropStatus()).textContent ?? '';
    expect(text).not.toMatch(/acrylic|mica/i);
    expect(text).not.toMatch(/batterySaver|osUnsupported|effectFailed/);
  });

  it('labels the blur fallback as experimental because it is only reachable through the explicit On choice', async () => {
    status = { active: 'blurFallback', reason: null };
    render(SettingsPanelSurface);
    expect((await backdropStatus()).textContent).toMatch(/experimental/i);
  });

  it('refreshes the status when Rust reports a change', async () => {
    render(SettingsPanelSurface);
    await backdropStatus();
    const before = statusCalls;
    status = { active: 'opaque', reason: 'highContrast' };
    await waitFor(() => expect(handlers.has('backdrop:changed')).toBe(true));
    handlers.get('backdrop:changed')!({ payload: null });
    await waitFor(() => expect(statusCalls).toBeGreaterThan(before));
    await waitFor(() => expect(screen.getByRole('status', { name: /panel backdrop/i }).textContent).toMatch(/high contrast/i));
  });

  it('a failing status command degrades to a neutral line instead of an error dialog', async () => {
    tauriMocks().invoke.mockImplementation(async (command: string, args?: Record<string, unknown>) => {
      if (command === 'get_backdrop_status') throw new Error('unavailable');
      if (rust.handlers[command]) return rust.handlers[command](args ?? {});
      return null;
    });
    render(SettingsPanelSurface);
    await backdropSelect();
    expect(screen.queryByRole('alert', { name: /panel backdrop/i })).toBeNull();
  });
});
