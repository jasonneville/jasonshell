import { fireEvent, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { win, type BottomBarEnv, type TaskWindow } from '../support/bottomBarHarness';
import { count, mountBar, settle, tile } from '../support/taskbarUxHarness';

// S1 (frontend half) of docs/audits/2026-12-04-taskbar-hover-click-ux-audit.md: a `taskbar-windows` frame that equals
// the previous one in everything the strip shows must not re-measure the strip or re-send an open gallery; a frame that
// differs in (hwnd, title, flags) must. Mocked IPC only.
let env: BottomBarEnv;
const rows = (): TaskWindow[] => [
  win('1', { processName: 'Editor', title: 'a.txt' }),
  win('2', { processName: 'Editor', title: 'b.txt', isActive: true }),
  win('3', { processName: 'Solo', title: 'Only' })
];
const galleryShows = () => env.ipc.argsOf('show_task_gallery').map((args) => args.args as Record<string, any>);
let clientWidth: ReturnType<typeof vi.spyOn>;

beforeEach(async () => {
  env = await mountBar(rows());
  clientWidth = vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get');
});
afterEach(() => clientWidth.mockRestore());

async function openGallery() {
  await fireEvent.click(tile(/^Editor/), { detail: 0 });
  await waitFor(() => expect(galleryShows()).toHaveLength(1));
}

describe('identical snapshots are free', () => {
  it('an equal frame does not refresh an open gallery', async () => {
    await openGallery();
    await env.snapshot(rows());
    await env.snapshot(rows());
    await settle(60);
    expect(galleryShows()).toHaveLength(1);
  });

  it('an equal frame does not re-measure the strip', async () => {
    await settle(30);
    clientWidth.mockClear();
    await env.snapshot(rows());
    await env.snapshot(rows());
    await settle(60);
    expect(clientWidth).not.toHaveBeenCalled();
  });

  it('an equal frame leaves the rendered tiles untouched', async () => {
    const before = tile('Only');
    await env.snapshot(rows());
    await settle(40);
    expect(tile('Only')).toBe(before);
  });
});

describe('relevant changes still propagate', () => {
  it('a title change refreshes the open gallery in place', async () => {
    await openGallery();
    const nonce = galleryShows()[0].nonce;
    await env.snapshot(rows().map((row) => (row.hwnd === '1' ? { ...row, title: 'renamed.txt' } : row)));
    await waitFor(() => expect(galleryShows()).toHaveLength(2));
    expect(galleryShows()[1]).toMatchObject({ nonce, refreshExisting: true });
    expect(galleryShows()[1].windows.map((item: TaskWindow) => item.title)).toContain('renamed.txt');
  });

  it('an active-flag change refreshes the open gallery', async () => {
    await openGallery();
    await env.snapshot(rows().map((row) => ({ ...row, isActive: row.hwnd === '1' })));
    await waitFor(() => expect(galleryShows()).toHaveLength(2));
  });

  it('a minimized-flag change refreshes the open gallery', async () => {
    await openGallery();
    await env.snapshot(rows().map((row) => (row.hwnd === '1' ? { ...row, isMinimized: true } : row)));
    await waitFor(() => expect(galleryShows()).toHaveLength(2));
  });

  it('a new window re-measures the strip', async () => {
    await settle(30);
    clientWidth.mockClear();
    await env.snapshot([...rows(), win('4', { processName: 'Fresh', title: 'New' })]);
    await waitFor(() => expect(clientWidth).toHaveBeenCalled());
    expect(tile('New')).toBeTruthy();
  });

  it('a title change of a tile outside the open gallery group still updates that tile', async () => {
    await env.snapshot(rows().map((row) => (row.hwnd === '3' ? { ...row, title: 'Only (edited)' } : row)));
    await waitFor(() => expect(tile('Only (edited)')).toBeTruthy());
    expect(count(env, 'show_task_gallery')).toBe(0);
  });
});
