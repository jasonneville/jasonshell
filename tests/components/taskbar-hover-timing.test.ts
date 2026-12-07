import { fireEvent } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { win, type BottomBarEnv } from '../support/bottomBarHarness';
import { advance, count, deferred, mountBar, tile } from '../support/taskbarUxHarness';

// H1/H4/H5/H7/H10 + keyboard focus (section 6) of docs/audits/2026-12-04-taskbar-hover-click-ux-audit.md.
// Fake timers (installed after mount): cold preview 180 ms, warm 30 ms (a preview/gallery shown or hidden < 400 ms ago),
// hide delay 250 ms, no id-allocation IPC, show returns the id it used. Mocked IPC only.
let env: BottomBarEnv;

beforeEach(async () => {
  env = await mountBar([
    win('1', { processName: 'Alpha', title: 'Doc A' }),
    win('2', { processName: 'Beta', title: 'Doc B' }),
    win('3', { processName: 'Gamma', title: 'Doc C' })
  ]);
  vi.useFakeTimers();
});
afterEach(() => vi.useRealTimers());

const shows = () => env.ipc.argsOf('show_task_window_preview').map((args) => args.request as Record<string, any>);
const hides = () => env.ipc.argsOf('hide_task_window_preview');
const enter = (name: string) => fireEvent.mouseEnter(tile(name));
const leave = (name: string) => fireEvent.mouseLeave(tile(name));
/** Hover a tile until its preview is up (cold). */
async function openPreviewOn(name: string) {
  await enter(name);
  await advance(180);
}

describe('H1/H4 cold open', () => {
  it('a cold hover shows the preview at 180 ms, not before', async () => {
    await enter('Doc A');
    await advance(179);
    expect(shows()).toHaveLength(0);
    await advance(1);
    expect(shows()).toHaveLength(1);
    expect(shows()[0]).toMatchObject({ hwnd: '1', title: 'Doc A', processName: 'Alpha' });
  });

  it('show is one IPC: no id allocation first, requestId omitted so Rust allocates on arrival', async () => {
    await openPreviewOn('Doc A');
    expect(count(env, 'allocate_task_preview_request_id')).toBe(0);
    expect(shows()).toHaveLength(1);
    expect('requestId' in shows()[0] && shows()[0].requestId !== undefined).toBe(false);
  });

  it('the id returned by show decides staleness: a late older show never takes the connector from a newer tile', async () => {
    const slow = deferred<number>();
    let calls = 0;
    env.ipc.on('show_task_window_preview', () => { calls += 1; return (calls === 1 ? slow.promise : 6) as never; });
    await openPreviewOn('Doc A'); // show #1 stays in flight
    await leave('Doc A');
    await enter('Doc B');
    await advance(30);
    expect(shows().map((request) => request.hwnd)).toEqual(['1', '2']);
    expect(tile('Doc B').classList.contains('task-button-preview-connected')).toBe(true);
    slow.resolve(5);
    await advance(0);
    expect(tile('Doc B').classList.contains('task-button-preview-connected')).toBe(true);
    expect(tile('Doc A').classList.contains('task-button-preview-connected')).toBe(false);
  });

  it('the tile that was shown becomes the connected tile once show returns', async () => {
    await openPreviewOn('Doc A');
    expect(tile('Doc A').classList.contains('task-button-preview-connected')).toBe(true);
  });

  it('the anchor rect is measured when the timer fires, not when the pointer entered', async () => {
    const button = tile('Doc A');
    let left = 10;
    button.getBoundingClientRect = () => ({ x: left, y: 0, left, top: 0, right: left + 100, bottom: 30, width: 100, height: 30, toJSON: () => ({}) }) as DOMRect;
    await fireEvent.mouseEnter(button);
    left = 250; // the strip reflowed during the dwell
    await advance(180);
    expect(shows()[0]).toMatchObject({ anchorLeft: 250, anchorWidth: 100 });
  });
});

describe('H1 warm switching', () => {
  it('while a preview is shown, entering a neighbour shows it after 30 ms and never hides in between', async () => {
    await openPreviewOn('Doc A');
    await leave('Doc A');
    await enter('Doc B');
    await advance(29);
    expect(shows()).toHaveLength(1);
    await advance(1);
    expect(shows().map((request) => request.hwnd)).toEqual(['1', '2']);
    expect(hides()).toHaveLength(0);
    expect(count(env, 'allocate_task_preview_request_id')).toBe(0);
  });

  it('a three-tile sweep stays warm: every later tile shows 30 ms after entry without a hide', async () => {
    await openPreviewOn('Doc A');
    await leave('Doc A'); await enter('Doc B'); await advance(30);
    await leave('Doc B'); await enter('Doc C'); await advance(30);
    expect(shows().map((request) => request.hwnd)).toEqual(['1', '2', '3']);
    expect(hides()).toHaveLength(0);
  });

  it('a sweep that passes a tile faster than the warm delay shows only the tile the pointer rests on', async () => {
    await openPreviewOn('Doc A');
    await leave('Doc A'); await enter('Doc B'); await advance(10);
    await leave('Doc B'); await enter('Doc C'); await advance(30);
    expect(shows().map((request) => request.hwnd)).toEqual(['1', '3']);
  });

  it('stays warm for 400 ms after the preview was hidden, then goes cold again', async () => {
    await openPreviewOn('Doc A');
    await leave('Doc A');
    await advance(250);
    expect(hides()).toHaveLength(1);
    await advance(300); // 300 ms after the hide: still warm
    await enter('Doc B');
    await advance(29);
    expect(shows()).toHaveLength(1);
    await advance(1);
    expect(shows().map((request) => request.hwnd)).toEqual(['1', '2']);

    await leave('Doc B');
    await advance(250);
    expect(hides()).toHaveLength(2);
    await advance(500); // 500 ms after the hide: cold
    await enter('Doc C');
    await advance(179);
    expect(shows()).toHaveLength(2);
    await advance(1);
    expect(shows().map((request) => request.hwnd)).toEqual(['1', '2', '3']);
  });

  it('a hover that has never shown anything is cold even right after another cold hover that was cancelled', async () => {
    await enter('Doc A');
    await advance(100);
    await leave('Doc A');
    await enter('Doc B');
    await advance(100);
    expect(shows()).toHaveLength(0);
    await advance(80);
    expect(shows().map((request) => request.hwnd)).toEqual(['2']);
  });
});

describe('H4/H5 hide', () => {
  it('leaving a tile hides after 250 ms (not 140 ms) with no id allocation and no requestId', async () => {
    await openPreviewOn('Doc A');
    await leave('Doc A');
    await advance(249);
    expect(hides()).toHaveLength(0);
    await advance(1);
    expect(hides()).toHaveLength(1);
    expect(hides()[0].requestId).toBeUndefined();
    expect(count(env, 'allocate_task_preview_request_id')).toBe(0);
  });

  it('entering the preview window cancels the pending hide', async () => {
    await openPreviewOn('Doc A');
    await leave('Doc A');
    await advance(200);
    await env.events.emit('task-preview:hover-enter', { source: 'preview' });
    await advance(1000);
    expect(hides()).toHaveLength(0);
  });

  it('leaving the preview window schedules the hide at the same 250 ms delay', async () => {
    await openPreviewOn('Doc A');
    await env.events.emit('task-preview:hide-request', { mode: 'schedule' });
    await advance(249);
    expect(hides()).toHaveLength(0);
    await advance(1);
    expect(hides()).toHaveLength(1);
  });

  it('an immediate hide request hides at once and without an id', async () => {
    await openPreviewOn('Doc A');
    await env.events.emit('task-preview:hide-request', { mode: 'immediate' });
    await advance(0);
    expect(hides()).toHaveLength(1);
    expect(hides()[0].requestId).toBeUndefined();
    expect(tile('Doc A').classList.contains('task-button-preview-connected')).toBe(false);
  });
});

describe('keyboard focus queues the preview (section 6)', () => {
  it('focusing a tile from the keyboard shows its preview at the cold delay; blur hides it after 250 ms', async () => {
    tile('Doc A').focus();
    await advance(179);
    expect(shows()).toHaveLength(0);
    await advance(1);
    expect(shows().map((request) => request.hwnd)).toEqual(['1']);
    tile('Doc A').blur();
    await advance(249);
    expect(hides()).toHaveLength(0);
    await advance(1);
    expect(hides()).toHaveLength(1);
  });

  it('arrowing from one focused tile to the next swaps the preview at the warm delay without a hide', async () => {
    tile('Doc A').focus();
    await advance(180);
    await fireEvent.keyDown(document.activeElement!, { key: 'ArrowRight' });
    expect(document.activeElement).toBe(tile('Doc B'));
    await advance(30);
    expect(shows().map((request) => request.hwnd)).toEqual(['1', '2']);
    expect(hides()).toHaveLength(0);
  });
});
