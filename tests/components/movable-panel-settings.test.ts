// Settings panel x movable chrome: the settings titlebar is the handle (grab dots first, state chip before close), controls in
// the titlebar never grab, the chrome is a sibling of the panel root, and typing in settings inputs never triggers the Alt keys.
// The movable assertions are RED until the Settings surface is migrated; the mount precondition passes today.
import { render, waitFor } from '@testing-library/svelte';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import SettingsPanelSurface from '../../src/components/SettingsPanelSurface.svelte';
import { defaultShellSettings } from '../../src/lib/settings';
import { createSettingsFeed } from '../support/settingsFeed';
import { key, nextPointer, pointer, stubPointerCapture } from '../support/movablePanelHarness';
import { tauriMocks } from './setup';

vi.mock('@tauri-apps/api/webviewWindow', () => ({ getCurrentWebviewWindow: () => ({ label: 'settings-panel', listen: (name: string, handler: unknown) => tauriMocks().listen(name, handler) }) }));
vi.mock('@tauri-apps/api/window', () => ({ getCurrentWindow: () => ({ label: 'settings-panel', listen: tauriMocks().listen }) }));

let feed: ReturnType<typeof createSettingsFeed>;
beforeEach(() => {
  localStorage.clear();
  stubPointerCapture();
  feed = createSettingsFeed();
  feed.project('settings', () => structuredClone(defaultShellSettings()));
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue(null);
  if (!Element.prototype.scrollIntoView) Element.prototype.scrollIntoView = () => undefined;
  tauriMocks().listen.mockResolvedValue(vi.fn());
  tauriMocks().invoke.mockImplementation(feed.wrap(async (command: string) => {
    if (command === 'get_backdrop_status') return { active: 'opaque', reason: 'osUnsupported' };
    if (command === 'list_search_plugins') return { plugins: [], loadErrors: [] };
    return null;
  }, 'settings-panel'));
});

const geometryCalls = () => tauriMocks().invoke.mock.calls.filter(([command]) => command === 'set_panel_geometry');

async function mount() {
  const view = render(SettingsPanelSurface);
  await waitFor(() => expect(feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  expect(view.container.querySelector('.settings-panel'), 'settings panel mounted').not.toBeNull();
  return view;
}

describe('settings-panel chrome', () => {
  it('the titlebar is the handle with grab dots first and the state chip before the close button; chrome is a sibling', async () => {
    const view = await mount();
    const root = document.querySelector<HTMLElement>('.js-movable-panel');
    expect(root, '.js-movable-panel on the settings root').not.toBeNull();
    expect(root!.classList.contains('settings-panel')).toBe(true);
    const handle = view.container.querySelector<HTMLElement>('.settings-titlebar')!;
    expect(handle.classList.contains('ph')).toBe(true);
    const dots = handle.querySelector('.grab-dots');
    expect(dots?.getAttribute('aria-hidden')).toBe('true');
    expect(handle.firstElementChild).toBe(dots);
    expect(handle.querySelector('.chip.state')?.textContent?.trim()).toBe('Default');
    expect([...document.querySelectorAll<HTMLElement>('.h')].map((rail) => rail.dataset.dir).sort()).toEqual(['b', 'bl', 'br', 'l', 'r']);
    expect(root!.contains(document.querySelector('.h')!.parentElement!)).toBe(false);
  });

  it('titlebar buttons and the settings search box never grab the panel', async () => {
    const view = await mount();
    const handle = view.container.querySelector<HTMLElement>('.settings-titlebar')!;
    const targets = [...handle.querySelectorAll<HTMLElement>('button, input, [role="searchbox"]')];
    expect(targets.length, 'the titlebar has controls').toBeGreaterThan(0);
    for (const target of targets) {
      const id = nextPointer();
      pointer('pointerdown', target, { screenX: 500, pointerId: id });
      pointer('pointermove', target, { screenX: 640, pointerId: id });
      pointer('pointerup', target, { screenX: 640, pointerId: id });
    }
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(geometryCalls()).toEqual([]);
  });

  it('Alt+Shift+Arrow typed in the settings search box is ignored', async () => {
    const view = await mount();
    const search = view.getByRole('searchbox', { name: 'Search settings' });
    const event = key(search, 'ArrowRight', { altKey: true, shiftKey: true });
    await new Promise((resolve) => setTimeout(resolve, 30));
    expect(event.defaultPrevented).toBe(false);
    expect(geometryCalls()).toEqual([]);
  });
});
