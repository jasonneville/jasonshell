import { fireEvent } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { win, type BottomBarEnv } from '../support/bottomBarHarness';
import { advance, mountBar, tile } from '../support/taskbarUxHarness';

// H7 of docs/audits/2026-12-04-taskbar-hover-click-ux-audit.md: capsule galleries open at 180 ms cold and 30 ms warm
// (warm is shared with single-tile previews), and a click on a hover-opened gallery focuses it. Mocked IPC only.
let env: BottomBarEnv;
const EDITOR = (title: string, hwnd: string, extra = {}) => win(hwnd, { processName: 'Editor', title, ...extra });

describe('H7 capsule gallery uses the same warm/cold clock', () => {
  afterEach(() => vi.useRealTimers());
  const shows = () => env.ipc.argsOf('show_task_window_preview').map((args) => args.request as Record<string, any>);
  const galleryShows = () => env.ipc.argsOf('show_task_gallery').map((args) => args.args as Record<string, any>);
  const galleryHides = () => env.ipc.argsOf('hide_task_gallery');
  const capsule = (label: RegExp) => tile(label);

  beforeEach(async () => {
    env = await mountBar([
      EDITOR('a.txt', '1'), EDITOR('b.txt', '2', { isActive: true }),
      win('3', { processName: 'Solo', title: 'Only' }),
      win('4', { processName: 'Notes', title: 'n1' }), win('5', { processName: 'Notes', title: 'n2' })
    ]);
    vi.useFakeTimers();
  });

  it('opens at 180 ms cold (not 300 ms)', async () => {
    await fireEvent.mouseEnter(capsule(/^Editor/));
    await advance(179);
    expect(galleryShows()).toHaveLength(0);
    await advance(1);
    expect(galleryShows()).toHaveLength(1);
  });

  it('opens 30 ms after entry while a single-tile preview is shown (preview to capsule is warm)', async () => {
    await fireEvent.mouseEnter(tile('Only'));
    await advance(300); // establish the shown state with a delay valid before and after the change
    expect(shows()).toHaveLength(1);
    await fireEvent.mouseLeave(tile('Only'));
    await fireEvent.mouseEnter(capsule(/^Editor/));
    await advance(29);
    expect(galleryShows()).toHaveLength(0);
    await advance(1);
    expect(galleryShows()).toHaveLength(1);
  });

  it('opens 30 ms after entry while another capsule gallery is shown (capsule to capsule is warm)', async () => {
    await fireEvent.mouseEnter(capsule(/^Editor/));
    await advance(300); // establish the shown state with a delay valid before and after the change
    expect(galleryShows()).toHaveLength(1);
    await fireEvent.mouseLeave(capsule(/^Editor/));
    await fireEvent.mouseEnter(capsule(/^Notes/));
    await advance(29);
    expect(galleryShows()).toHaveLength(1);
    await advance(1);
    expect(galleryShows().map((request) => request.groupKey)).toHaveLength(2);
    expect(galleryShows()[1].label).toBe('Notes');
  });

  it('a single-tile preview opens 30 ms after entry while a capsule gallery is shown (capsule to tile is warm)', async () => {
    await fireEvent.mouseEnter(capsule(/^Editor/));
    await advance(300); // establish the shown state with a delay valid before and after the change
    await fireEvent.mouseLeave(capsule(/^Editor/));
    await fireEvent.mouseEnter(tile('Only'));
    await advance(29);
    expect(shows()).toHaveLength(0);
    await advance(1);
    expect(shows().map((request) => request.hwnd)).toEqual(['3']);
  });

  it('a click on a gallery opened by hover focuses it instead of closing it', async () => {
    await fireEvent.mouseEnter(capsule(/^Editor/));
    await advance(300); // establish the shown state with a delay valid before and after the change
    expect(galleryShows()).toHaveLength(1);
    expect(galleryShows()[0].focusGallery).toBe(false);
    const nonce = galleryShows()[0].nonce;
    const before = env.ipc.calls.length;
    await fireEvent.click(capsule(/^Editor/), { detail: 1 });
    await advance(10);
    expect(galleryHides()).toHaveLength(0);
    expect(capsule(/^Editor/).getAttribute('aria-expanded')).toBe('true');
    const after = env.ipc.calls.slice(before);
    expect(after.some((call) => /gallery/.test(call.command) && JSON.stringify(call.args).includes('"focusGallery":true'))).toBe(true);
    expect(after.some((call) => call.command === 'show_task_gallery' && call.args.args && (call.args.args as { nonce: string }).nonce !== nonce && !(call.args.args as { focusGallery: boolean }).focusGallery)).toBe(false);
  });

  it('a second click on a gallery that was opened by click still closes it', async () => {
    await fireEvent.click(capsule(/^Editor/), { detail: 0 });
    await advance(0);
    expect(galleryShows()).toHaveLength(1);
    expect(galleryShows()[0].focusGallery).toBe(true);
    await fireEvent.click(capsule(/^Editor/), { detail: 0 });
    await advance(0);
    expect(galleryHides()).toHaveLength(1);
  });
});
