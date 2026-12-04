import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import BottomBar from '../../src/components/BottomBar.svelte';
import { installBottomBarEnv, win, type BottomBarEnv, type TaskWindow } from '../support/bottomBarHarness';

// PRD-24: taskbar entries gain `onCurrentDesktop: boolean` (+ `desktopIndex: number | null`). A task on another desktop
// shows "On Desktop N": a `data-other-desktop="true"` attribute on its tile button and an accessible description.
// Tasks on the current desktop (or from an older payload without the field) render exactly as before.
let env: BottomBarEnv;
beforeEach(() => { env = installBottomBarEnv({ windows: [] }); });
afterEach(() => undefined);

const desk = (hwnd: string, extra: Record<string, unknown>, over: Partial<TaskWindow> = {}) => win(hwnd, { ...over, ...extra } as never);
async function mount(windows: TaskWindow[]) {
  env = installBottomBarEnv({ windows });
  render(BottomBar);
  await waitFor(() => expect(env.feed.subscribers('taskbar-windows').map((sub) => sub.label)).toEqual(['bottom-bar']));
  await waitFor(() => expect(env.feed.ackCalls.some((ack) => ack.topic === 'settings')).toBe(true));
  await new Promise((resolve) => setTimeout(resolve, 20));
  env.ipc.reset();
}
const tile = (title: string) => screen.getByRole('button', { name: new RegExp(title) });
const description = (element: HTMLElement) => {
  const inline = element.getAttribute('aria-description');
  if (inline) return inline;
  const ids = (element.getAttribute('aria-describedby') ?? '').split(/\s+/).filter(Boolean);
  return ids.map((id) => document.getElementById(id)?.textContent ?? '').join(' ').trim();
};

describe('PRD-24 bottom bar other-desktop marker', () => {
  it('marks a task on another desktop with data-other-desktop and an "On Desktop N" description', async () => {
    await mount([
      desk('1', { onCurrentDesktop: true, desktopIndex: 1 }, { processName: 'Alpha', title: 'Here' }),
      desk('2', { onCurrentDesktop: false, desktopIndex: 2 }, { processName: 'Beta', title: 'There' })
    ]);
    const other = tile('There');
    expect(other.getAttribute('data-other-desktop')).toBe('true');
    expect(description(other)).toMatch(/On Desktop 2/);
  });

  it('leaves current-desktop tiles unmarked and undescribed', async () => {
    await mount([desk('1', { onCurrentDesktop: true, desktopIndex: 1 }, { processName: 'Alpha', title: 'Here' })]);
    const here = tile('Here');
    expect(here.getAttribute('data-other-desktop')).not.toBe('true');
    expect(description(here)).not.toMatch(/On Desktop/);
  });

  it('an older payload without the field behaves exactly like today (no marker)', async () => {
    await mount([win('1', { processName: 'Alpha', title: 'Legacy' })]);
    expect(tile('Legacy').getAttribute('data-other-desktop')).not.toBe('true');
    expect(description(tile('Legacy'))).not.toMatch(/On Desktop/);
  });

  it('an other-desktop task without a known index is still marked, with a generic description', async () => {
    await mount([desk('2', { onCurrentDesktop: false, desktopIndex: null }, { processName: 'Beta', title: 'Unknown' })]);
    expect(tile('Unknown').getAttribute('data-other-desktop')).toBe('true');
    expect(description(tile('Unknown'))).toMatch(/other desktop|On Desktop/i);
    expect(description(tile('Unknown'))).not.toMatch(/Desktop (null|undefined|NaN)/);
  });

  it('the marker follows the next snapshot when the user switches desktop', async () => {
    await mount([desk('2', { onCurrentDesktop: false, desktopIndex: 2 }, { processName: 'Beta', title: 'Moving' })]);
    expect(tile('Moving').getAttribute('data-other-desktop')).toBe('true');
    await env.snapshot([desk('2', { onCurrentDesktop: true, desktopIndex: 2 }, { processName: 'Beta', title: 'Moving' })]);
    await waitFor(() => expect(tile('Moving').getAttribute('data-other-desktop')).not.toBe('true'));
  });

  it('activating an other-desktop task uses the existing activation path', async () => {
    await mount([desk('2', { onCurrentDesktop: false, desktopIndex: 2 }, { processName: 'Beta', title: 'There' })]);
    await fireEvent.click(tile('There'));
    await waitFor(() => expect(env.ipc.argsOf('activate_task_window')).toEqual([{ hwnd: '2', minimizeIfActive: false }]));
  });

  it('a marked tile does not rename the group (the name stays the process and window count)', async () => {
    await mount([desk('2', { onCurrentDesktop: false, desktopIndex: 3 }, { processName: 'Beta', title: 'There' })]);
    expect(screen.getByRole('group', { name: 'Beta, 1 window' })).toBeTruthy();
  });
});
