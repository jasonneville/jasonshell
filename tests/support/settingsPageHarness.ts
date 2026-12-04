// Shared IPC stand-in + mount helpers for the per-page Settings component tests (contract section 6).
// Each test file still declares its own `vi.mock` of the Tauri window modules (they must be hoisted per file).
import { render, waitFor, within, fireEvent, type RenderResult } from '@testing-library/svelte';
import { expect, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import type { UpdaterStatus } from '../../src/ipc/bindings';
import { defaultShellSettings } from '../../src/lib/settings';
import { IDLE_UPDATER, MISSING_SPEECH_MODEL, createSettingsFeed } from './settingsFeed';
import { createUiStateIpc, type UiStateIpc } from './uiStateIpc';
import type { FakeStateFeed } from './mockStateFeed';
import { tauriMocks } from '../components/setup';

export const HOTKEY_ACTIONS = ['search', 'terminal', 'stackBrowser', 'speechTranscription', 'snipping', 'processManager', 'settings', 'quickCommands'];
export type PluginList = { plugins: any[]; loadErrors: { file: string; message: string }[] };

export interface PageHarness {
  committed: ReturnType<typeof defaultShellSettings>;
  saves: any[];
  feed: FakeStateFeed;
  updater: UpdaterStatus;
  plugins: PluginList;
  /** Replace to delay or fail `list_search_plugins`. */
  pluginReply: (() => Promise<PluginList>) | null;
  publishUpdater(status: UpdaterStatus): void;
  calls(command: string): unknown[][];
  /** Present when installed with `{ uiState: true }`: the Rust UI-state store (preferences, themes). */
  ui: UiStateIpc | null;
}

/** Installs the Tauri mock implementation. Call from `beforeEach` after `localStorage.clear()`. */
export function installSettingsIpc(configure?: (h: PageHarness) => void, options: { uiState?: boolean; onboarding?: 'complete' | 'fresh' } = {}): PageHarness {
  const h = {} as PageHarness;
  h.committed = defaultShellSettings();
  h.saves = [];
  h.updater = { state: 'idle', currentVersion: '0.1.0' };
  h.plugins = { plugins: [], loadErrors: [] };
  h.pluginReply = null;
  h.ui = options.uiState ? createUiStateIpc(undefined, 'settings-panel') : null;
  if (h.ui) {
    // A Rust-confirmed snapshot with no saved preferences is a first run and opens Settings on "Get started" (PRD-55).
    // Page tests are about other pages, so they start from a completed tour unless a test asks for `onboarding: 'fresh'`.
    if (options.onboarding !== 'fresh') h.ui.seed('preferences', { onboarding: { completedVersion: 1 } });
    h.feed = h.ui.feed;
    h.feed.publish('settings', h.committed);
    h.feed.publish('speech-model', { ...MISSING_SPEECH_MODEL });
    h.feed.publish('updater', { ...IDLE_UPDATER });
  } else {
    h.feed = createSettingsFeed();
  }
  h.feed.project('settings', () => structuredClone(h.committed));
  h.feed.project('updater', () => h.updater);
  h.publishUpdater = (status) => { h.updater = status; h.feed.publish('updater', status); };
  h.calls = (command) => tauriMocks().invoke.mock.calls.filter(([name]) => name === command) as unknown[][];
  configure?.(h);
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  if (!Element.prototype.scrollIntoView) Element.prototype.scrollIntoView = () => undefined;
  tauriMocks().listen.mockResolvedValue(vi.fn());
  tauriMocks().invoke.mockImplementation(h.feed.wrap(async (command: string, args?: any) => {
    if (h.ui && command in h.ui.handlers) return h.ui.handlers[command](args);
    switch (command) {
      case 'get_standard_hotkey_status':
        return { revision: 1, bindings: HOTKEY_ACTIONS.map((action, index) => ({ action, id: index + 1, binding: (h.committed.hotkeys as any)[action], active: true, reason: null, state: 'active' })) };
      case 'list_search_plugins':
        return h.pluginReply ? h.pluginReply() : structuredClone(h.plugins);
      case 'get_backdrop_status': return { active: 'opaque', reason: 'osUnsupported' };
      case 'save_shell_settings':
        h.committed = structuredClone(args.settings);
        h.saves.push(structuredClone(h.committed));
        h.feed.publish('settings', null);
        return structuredClone(h.committed);
      case 'begin_standard_hotkey_capture':
        return { leaseId: 'lease-1', revision: Number(args?.request?.revision), sequence: 0, expiresInMs: 2000, registeredBindings: [] };
      case 'hide_settings_panel': case 'end_standard_hotkey_capture': return null;
      default: return null;
    }
  }, 'settings-panel'));
  return h;
}

const escape = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
export const pageName = (label: string) => new RegExp(`^${escape(label)}(?![\\w&])`);

/** Mounts the production surface, waits for the loaded settings, and returns navigation helpers. */
export async function mountSettings(h: PageHarness) {
  const view = render(SettingsPanelSurface);
  await waitFor(() => expect(h.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  const nav = view.getByRole('navigation', { name: 'Settings sections' });
  const go = async (label: string) => { await fireEvent.click(within(nav).getByRole('button', { name: pageName(label) })); };
  const page = (id: string) => view.container.querySelector(`section[data-settings-page="${id}"]`) as HTMLElement;
  const hides = () => h.calls('hide_settings_panel');
  return { view, nav, go, page, hides };
}

/** A toggle filter may be a pressed button, a switch or a checkbox: find whichever the page renders. */
export function findToggle(scope: HTMLElement, name: string | RegExp): HTMLElement {
  for (const role of ['button', 'switch', 'checkbox'] as const) {
    const found = within(scope).queryByRole(role, { name });
    if (found) return found;
  }
  throw new Error(`No toggle named ${String(name)}`);
}
export const isOn = (el: HTMLElement) => el.getAttribute('aria-pressed') === 'true' || el.getAttribute('aria-checked') === 'true' || (el as HTMLInputElement).checked === true;

export type { RenderResult };

/** Opens a Settings page through the sidebar (all pages stay mounted; inactive ones are `hidden`). */
export async function openSettingsPage(view: { getByRole: RenderResult<any>['getByRole'] }, label: string) {
  const nav = view.getByRole('navigation', { name: 'Settings sections' });
  await fireEvent.click(within(nav).getByRole('button', { name: pageName(label) }));
}

/** Renders the production surface and opens `label` through the sidebar. */
export async function renderSettingsOn(label: string) {
  const view = render(SettingsPanelSurface);
  await openSettingsPage(view, label);
  return view;
}
