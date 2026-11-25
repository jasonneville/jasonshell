import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import TopBar from '../../src/components/TopBar.svelte';
import { dragDrop, installTopBarEnv, pointerEvent, stubSiblingRects, type TopBarEnv } from '../support/topBarHarness';

// Pinned folder rail: rendering, open, pointer reorder, context menu, drops, persistence through the backend.
vi.mock('@tauri-apps/api/event', async () => (await import('../support/topBarHarness')).eventMockFactory());
vi.mock('@tauri-apps/api/window', async () => (await import('../support/topBarHarness')).windowMockFactory());
vi.mock('@tauri-apps/api/webviewWindow', async () => (await import('../support/topBarHarness')).webviewMockFactory());

const PINS = [
  { id: 'a', name: 'Alpha', path: 'C:\\work\\alpha' },
  { id: 'b', name: 'Beta', path: 'C:\\work\\beta' },
  { id: 'c', name: 'Gamma', path: 'C:\\work\\gamma' }
];
let env: TopBarEnv;
let restoreRects: () => void;

beforeEach(() => {
  env = installTopBarEnv({ pins: PINS });
  restoreRects = stubSiblingRects();
});
afterEach(() => restoreRects());

async function mount() {
  render(TopBar);
  await screen.findByRole('button', { name: 'Open pinned folder Alpha' });
  await waitFor(() => expect(env.events.listenerCount('context-menu-overlay:select')).toBe(1));
  env.ipc.reset();
}
const pin = (name: string) => screen.getByRole('button', { name: `Open pinned folder ${name}` });
const names = () => screen.getAllByRole('button').map((button) => button.getAttribute('aria-label') ?? '')
  .filter((label) => label.startsWith('Open pinned folder ')).map((label) => label.replace('Open pinned folder ', ''));
const settle = (ms = 20) => new Promise((resolve) => setTimeout(resolve, ms));
const press = (target: Element, x: number, extra: { button?: number; pointerId?: number } = {}) => fireEvent(target, pointerEvent('pointerdown', { x, ...extra }));
const move = (target: Element, x: number) => fireEvent(target, pointerEvent('pointermove', { x }));
const release = (target: Element, x: number) => fireEvent(target, pointerEvent('pointerup', { x }));
const stackShows = () => env.ipc.argsOf('show_stack_popup').map((args) => args.request as { path: string; anchorLeft: number; anchorWidth: number; requestId: string });

describe('rendering and opening', () => {
  it('shows the backend pins in order under the pinned folders toolbar', async () => {
    await mount();
    expect(screen.getByRole('toolbar', { name: 'Pinned folders' })).toBeTruthy();
    expect(names()).toEqual(['Alpha', 'Beta', 'Gamma']);
  });

  it('hydration shows the pins from the first feed frame, with no pull command', async () => {
    render(TopBar);
    await screen.findByRole('button', { name: 'Open pinned folder Alpha' });
    await settle(50);
    expect(env.feed.subscribeCalls.filter((call) => call.topic === 'stack-pins')).toHaveLength(1);
    expect(env.commands()).not.toContain('list_pinned_stack_folders');
  });

  it('a backend failure leaves an empty rail instead of crashing the bar', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    env.feed.fail('stack-pins', 'failed');
    render(TopBar);
    await screen.findByRole('button', { name: 'Open search' });
    await waitFor(() => expect(env.feed.subscribers('stack-pins').map((sub) => sub.label)).toEqual(['top-bar']));
    await settle();
    expect(names()).toEqual([]);
    errors.mockRestore();
  });

  it('a click opens the stack popup for that folder anchored to the pin and expands the Stack Browser control', async () => {
    await mount();
    await fireEvent.click(pin('Beta'));
    await waitFor(() => expect(stackShows()).toHaveLength(1));
    expect(stackShows()[0]).toMatchObject({ path: 'C:\\work\\beta' });
    expect(typeof stackShows()[0].anchorLeft).toBe('number');
    expect(typeof stackShows()[0].anchorWidth).toBe('number');
    expect(typeof stackShows()[0].requestId).toBe('string');
    await waitFor(() => expect(screen.getByRole('button', { name: 'Toggle Stack Browser' }).getAttribute('aria-expanded')).toBe('true'));
  });

  it('opening a pin closes Search first', async () => {
    await mount();
    await fireEvent.click(screen.getByRole('button', { name: 'Open search' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Open search' }).getAttribute('aria-expanded')).toBe('true'));
    env.ipc.reset();
    await fireEvent.click(pin('Alpha'));
    await waitFor(() => expect(stackShows()).toHaveLength(1));
    const list = env.commands();
    expect(list.indexOf('hide_search_panel')).toBeGreaterThanOrEqual(0);
    expect(list.indexOf('hide_search_panel')).toBeLessThan(list.indexOf('show_stack_popup'));
  });

  it('a failed popup show leaves the Stack Browser collapsed', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    env.ipc.on('show_stack_popup', () => { throw new Error('no window'); });
    await mount();
    await fireEvent.click(pin('Alpha'));
    await waitFor(() => expect(env.commands()).toContain('show_stack_popup'));
    await settle();
    expect(screen.getByRole('button', { name: 'Toggle Stack Browser' }).getAttribute('aria-expanded')).toBe('false');
    errors.mockRestore();
  });

  it('a stack-pins feed snapshot replaces the rail, including removals and additions', async () => {
    await mount();
    env.feed.publish('stack-pins', [PINS[2], { id: 'd', name: 'Delta', path: 'C:\\work\\delta' }]);
    await waitFor(() => expect(names()).toEqual(['Gamma', 'Delta']));
  });
});

describe('keyboard on the rail', () => {
  it('arrow keys move focus between pins and Enter opens the focused one', async () => {
    await mount();
    const toolbar = screen.getByRole('toolbar', { name: 'Pinned folders' });
    toolbar.focus();
    await fireEvent.keyDown(toolbar, { key: 'ArrowRight' });
    expect(document.activeElement).toBe(pin('Alpha'));
    await fireEvent.keyDown(toolbar, { key: 'ArrowRight' });
    expect(document.activeElement).toBe(pin('Beta'));
    await fireEvent.keyDown(toolbar, { key: 'ArrowLeft' });
    expect(document.activeElement).toBe(pin('Alpha'));
    await fireEvent.keyDown(toolbar, { key: 'ArrowRight' });
    await fireEvent.keyDown(toolbar, { key: 'Enter' });
    await waitFor(() => expect(stackShows().map((show) => show.path)).toEqual(['C:\\work\\beta']));
  });

  it('focus stops at the last pin', async () => {
    await mount();
    const toolbar = screen.getByRole('toolbar', { name: 'Pinned folders' });
    for (let i = 0; i < 6; i += 1) await fireEvent.keyDown(toolbar, { key: 'ArrowRight' });
    expect(document.activeElement).toBe(pin('Gamma'));
  });
});

describe('pointer press and reorder', () => {
  it('a press-release without movement opens the folder, holding popup focus loss only for the duration', async () => {
    await mount();
    const button = pin('Beta');
    await press(button, 10);
    await waitFor(() => expect(env.commands()).toContain('begin_stack_popup_focus_loss_hold'));
    await release(button, 10);
    await waitFor(() => expect(stackShows()).toHaveLength(1));
    await waitFor(() => expect(env.commands()).toContain('end_stack_popup_focus_loss_hold'));
    const list = env.commands();
    expect(list.indexOf('begin_stack_popup_focus_loss_hold')).toBeLessThan(list.indexOf('show_stack_popup'));
    expect(list.indexOf('show_stack_popup')).toBeLessThan(list.indexOf('end_stack_popup_focus_loss_hold'));
    // The click that follows the press is swallowed: still one show.
    await fireEvent.click(button);
    await settle();
    expect(stackShows()).toHaveLength(1);
    expect(env.ipc.callsOf('reorder_pinned_stack_folders')).toHaveLength(0);
  });

  it('movement under the drag threshold still counts as a click', async () => {
    await mount();
    const button = pin('Alpha');
    await press(button, 10);
    await move(button, 13);
    await release(button, 13);
    await waitFor(() => expect(stackShows()).toHaveLength(1));
    expect(env.ipc.callsOf('reorder_pinned_stack_folders')).toHaveLength(0);
  });

  it('dragging past the threshold over a neighbour persists the new order and does not open the folder', async () => {
    await mount();
    const button = pin('Alpha');
    await press(button, 10);
    await move(button, 14);
    await move(button, 55);
    await release(button, 55);
    await waitFor(() => expect(env.ipc.argsOf('reorder_pinned_stack_folders')).toEqual([{ orderedPaths: ['C:\\work\\beta', 'C:\\work\\alpha', 'C:\\work\\gamma'] }]));
    await waitFor(() => expect(names()).toEqual(['Beta', 'Alpha', 'Gamma']));
    await waitFor(() => expect(env.commands()).toContain('end_stack_popup_focus_loss_hold'));
    expect(stackShows()).toHaveLength(0);
    // The click generated by the drop release is suppressed once.
    await fireEvent.click(button);
    await settle();
    expect(stackShows()).toHaveLength(0);
    await fireEvent.click(button);
    await waitFor(() => expect(stackShows()).toHaveLength(1));
  });

  it('dragging to the far end moves the pin last', async () => {
    await mount();
    const button = pin('Alpha');
    await press(button, 10);
    await move(button, 200);
    await release(button, 200);
    await waitFor(() => expect(env.ipc.argsOf('reorder_pinned_stack_folders')[0]).toEqual({ orderedPaths: ['C:\\work\\beta', 'C:\\work\\gamma', 'C:\\work\\alpha'] }));
  });

  it('a drag that ends where it started changes nothing', async () => {
    await mount();
    const button = pin('Beta');
    await press(button, 50);
    await move(button, 60);
    await move(button, 52);
    await release(button, 52);
    await settle();
    expect(env.ipc.callsOf('reorder_pinned_stack_folders')).toHaveLength(0);
  });

  it('Escape cancels a drag in flight: nothing is persisted and the focus hold is released', async () => {
    await mount();
    const button = pin('Alpha');
    await press(button, 10);
    await move(button, 90);
    await fireEvent.keyDown(window, { key: 'Escape' });
    await waitFor(() => expect(env.commands()).toContain('end_stack_popup_focus_loss_hold'));
    await release(button, 90);
    await settle();
    expect(env.ipc.callsOf('reorder_pinned_stack_folders')).toHaveLength(0);
    expect(stackShows()).toHaveLength(0);
  });

  it('a pointer cancel releases the hold without acting', async () => {
    await mount();
    const button = pin('Alpha');
    await press(button, 10);
    await fireEvent(button, pointerEvent('pointercancel', { x: 10 }));
    await waitFor(() => expect(env.commands()).toContain('end_stack_popup_focus_loss_hold'));
    expect(stackShows()).toHaveLength(0);
  });

  it('pressing a pin while the stack popup is open switches folders instead of requesting a close', async () => {
    await mount();
    await fireEvent.click(screen.getByRole('button', { name: 'Toggle Stack Browser' }));
    await waitFor(() => expect(screen.getByRole('button', { name: 'Toggle Stack Browser' }).getAttribute('aria-expanded')).toBe('true'));
    env.ipc.reset();
    await fireEvent.pointerDown(pin('Beta'));
    await settle();
    expect(env.ipc.callsOf('toggle_stack_popup')).toHaveLength(0);
    await fireEvent.pointerDown(document.body);
    await waitFor(() => expect(env.ipc.argsOf('toggle_stack_popup')).toEqual([{ closeOnly: true }]));
  });

  it('unmounting during a press releases the popup focus hold', async () => {
    const { unmount } = render(TopBar);
    await screen.findByRole('button', { name: 'Open pinned folder Alpha' });
    await press(pin('Alpha'), 10);
    await waitFor(() => expect(env.commands()).toContain('begin_stack_popup_focus_loss_hold'));
    unmount();
    await waitFor(() => expect(env.commands()).toContain('end_stack_popup_focus_loss_hold'));
  });

  it('only the primary button starts a press', async () => {
    await mount();
    await press(pin('Alpha'), 10, { button: 2 });
    await settle();
    expect(env.commands()).not.toContain('begin_stack_popup_focus_loss_hold');
  });

  it('a rejected reorder shows the last order the feed delivered', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    env.ipc.on('reorder_pinned_stack_folders', () => { throw new Error('write failed'); });
    await mount();
    const button = pin('Alpha');
    await press(button, 10);
    await move(button, 200);
    await release(button, 200);
    await waitFor(() => expect(env.commands()).toContain('reorder_pinned_stack_folders'));
    await waitFor(() => expect(names()).toEqual(['Alpha', 'Beta', 'Gamma']));
    expect(env.commands()).not.toContain('list_pinned_stack_folders');
    errors.mockRestore();
  });
});

describe('context menu', () => {
  async function openMenu(name = 'Beta') {
    await fireEvent.contextMenu(pin(name), { clientX: 30, clientY: 12 });
    await waitFor(() => expect(env.ipc.callsOf('show_context_menu_overlay')).toHaveLength(1));
    return env.ipc.argsOf('show_context_menu_overlay')[0].request as { source: string; kind: string; token: string; x: number; y: number };
  }
  const select = (request: { source: string; kind: string; token: string }, action: string, overrides: Record<string, unknown> = {}) =>
    env.events.emit('context-menu-overlay:select', { source: request.source, kind: request.kind, token: request.token, action, ...overrides });

  it('right-click asks for the shared overlay with a fresh token and the pointer position', async () => {
    await mount();
    const request = await openMenu();
    expect(request).toMatchObject({ source: 'top-bar', kind: 'pin', x: 30, y: 12 });
    expect(request.token.length).toBeGreaterThan(0);
  });

  it('Unpin removes exactly that folder through the backend', async () => {
    await mount();
    const request = await openMenu('Beta');
    await select(request, 'unpin');
    await waitFor(() => expect(env.ipc.argsOf('unpin_stack_folder')).toEqual([{ path: 'C:\\work\\beta' }]));
    await waitFor(() => expect(names()).toEqual(['Alpha', 'Gamma']));
  });

  it('Open shows the stack popup and Open in VS Code opens the folder externally', async () => {
    await mount();
    let request = await openMenu('Gamma');
    await select(request, 'open');
    await waitFor(() => expect(stackShows().map((show) => show.path)).toEqual(['C:\\work\\gamma']));
    env.ipc.reset();
    request = await openMenu('Alpha');
    await select(request, 'openInVscode');
    await waitFor(() => expect(env.ipc.argsOf('open_stack_folder_in_vscode')).toEqual([{ path: 'C:\\work\\alpha' }]));
  });

  it('a selection with the wrong token, source or kind is ignored; the token is single use', async () => {
    await mount();
    const request = await openMenu('Beta');
    await select(request, 'unpin', { token: 'forged' });
    await select(request, 'unpin', { source: 'bottom-bar' });
    await select(request, 'unpin', { kind: 'launcher' });
    await settle();
    expect(env.ipc.callsOf('unpin_stack_folder')).toHaveLength(0);
    await select(request, 'unpin');
    await waitFor(() => expect(env.ipc.callsOf('unpin_stack_folder')).toHaveLength(1));
    await select(request, 'unpin');
    await settle();
    expect(env.ipc.callsOf('unpin_stack_folder')).toHaveLength(1);
  });

  it('an unknown action does nothing', async () => {
    await mount();
    const request = await openMenu('Beta');
    await select(request, 'format-disk');
    await settle();
    expect(env.ipc.callsOf('unpin_stack_folder')).toHaveLength(0);
    expect(stackShows()).toHaveLength(0);
  });
});

describe('dropping folders to pin them', () => {
  const dropOnRail = (paths: string[]) => {
    const data: Record<string, string> = { 'text/plain': paths.join('\n') };
    return fireEvent.drop(screen.getByRole('toolbar', { name: 'Pinned folders' }), {
      dataTransfer: { types: ['text/plain'], files: [], getData: (type: string) => data[type] ?? '' }
    });
  };

  it('dropping a folder path on the rail pins it, reports success, and opens it', async () => {
    await mount();
    await dropOnRail(['C:\\work\\delta']);
    await waitFor(() => expect(env.ipc.argsOf('pin_stack_folder')).toEqual([{ path: 'C:\\work\\delta' }]));
    expect((await screen.findByText('Pinned folder')).textContent).toBe('Pinned folder');
    await waitFor(() => expect(stackShows().map((show) => show.path)).toEqual(['C:\\work\\delta']));
    expect(await screen.findByRole('button', { name: 'Open pinned folder delta' })).toBeTruthy();
  });

  it('a drop the backend rejects reports an error and opens nothing', async () => {
    const errors = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    env.ipc.on('pin_stack_folder', () => { throw new Error('not a folder'); });
    await mount();
    await dropOnRail(['C:\\work\\readme.txt']);
    expect((await screen.findByText('Drop a folder path, not a file or unavailable location')).textContent).toBe('Drop a folder path, not a file or unavailable location');
    expect(stackShows()).toHaveLength(0);
    errors.mockRestore();
  });

  it('a native drag-drop of several folders pins each and opens the first', async () => {
    await mount();
    expect(dragDrop.handlers.size).toBeGreaterThan(0);
    for (const handler of dragDrop.handlers) handler({ payload: { type: 'drop', paths: ['C:\\work\\one', 'C:\\work\\two'] } });
    await waitFor(() => expect(env.ipc.argsOf('pin_stack_folder')).toEqual([{ path: 'C:\\work\\one' }, { path: 'C:\\work\\two' }]));
    expect((await screen.findByText('Pinned 2 folders')).textContent).toBe('Pinned 2 folders');
    await waitFor(() => expect(stackShows().map((show) => show.path)).toEqual(['C:\\work\\one']));
  });

  it('native drag events that are not drops are ignored', async () => {
    await mount();
    for (const handler of dragDrop.handlers) handler({ payload: { type: 'over', position: { x: 1, y: 1 } } });
    await settle();
    expect(env.ipc.callsOf('pin_stack_folder')).toHaveLength(0);
  });

  it('a drop with no usable path says so', async () => {
    await mount();
    for (const handler of dragDrop.handlers) handler({ payload: { type: 'drop', paths: ['   '] } });
    expect((await screen.findByText('Drop a folder to pin it')).textContent).toBe('Drop a folder to pin it');
    expect(env.ipc.callsOf('pin_stack_folder')).toHaveLength(0);
  });
});
