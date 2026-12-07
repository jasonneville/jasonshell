import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick as svelteTick } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { baseOf, deferred, overrides, resetHarness, root } from '../support/stackSurfaceHarness';
import { formatStackModified } from '../../src/lib/stackRowDisplay';
import { formatStackSize } from '../../src/lib/stackPopupState';

vi.mock('@tauri-apps/api/core', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/event', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/window', async () => import('../support/stackSurfaceHarness'));

import StackPopupSurface from '../../src/components/StackPopupSurface.svelte';

// Spread hover card (RED until implemented). Hook contract:
//   ONE `.stack-spread-hovercard` element in StackSpreadView (never per cell), outside [role=grid], aria-hidden="true",
//   not focusable (no tabindex>=0, no focusable descendants), pointer-events:none. Rendered only while shown.
//   Opens 500ms after the pointer enters a cell (pointerover/pointerenter/mouseover/mouseenter all accepted as "enter").
//   Text: full name, typeLabel, size (files only, formatStackSize), "Modified <formatStackModified>", attribute
//   labels (Hidden/System/Read-only/Link) when present, "<Git label> in Git" is NOT required here.
//   Hides on: leave, pointerdown, body scroll, contextmenu, Escape keydown, filter/navigation entry changes.
//   Cells carry no native `title`. Retained (disabled) cells never open a card. Details never renders the card.
const MEASURED = '[data-stack-view-host], .stack-spread-body, .details-body';
const geo = { w: 1000, h: 120 };
const MOD = Date.UTC(2024, 2, 5, 14, 30);
const docs = `${root}\\docs`;
const item = (parent: string, name: string, kind: 'file' | 'folder', extra: Record<string, unknown> = {}) => ({
  path: `${parent}\\${name}`, name, kind, typeLabel: kind === 'folder' ? 'File folder' : 'Text Document',
  sizeBytes: kind === 'file' ? 2048 : null, modifiedAt: MOD,
  isHidden: false, isReadonly: false, isSystem: false, isSymlink: false, isReparsePoint: false, ...extra
});
const rootItems = () => [
  item(root, 'docs', 'folder'),
  item(root, 'alpha.txt', 'file'),
  item(root, 'secret.cfg', 'file', { isHidden: true, isReadonly: true, typeLabel: 'CFG File', sizeBytes: 5, modifiedAt: null }),
  item(root, 'beta.txt', 'file', { sizeBytes: 3 * 1024 * 1024 })
];
function mockGeometry() {
  const rect = HTMLElement.prototype.getBoundingClientRect;
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    return this.matches(MEASURED)
      ? { x: 0, y: 0, top: 0, left: 0, right: geo.w, bottom: geo.h, width: geo.w, height: geo.h, toJSON: () => ({}) }
      : rect.call(this);
  });
  const ch = Object.getOwnPropertyDescriptor(Element.prototype, 'clientHeight')!.get!;
  const cw = Object.getOwnPropertyDescriptor(Element.prototype, 'clientWidth')!.get!;
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockImplementation(function (this: Element) { return this.matches(MEASURED) ? geo.h : ch.call(this); });
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockImplementation(function (this: Element) { return this.matches(MEASURED) ? geo.w : cw.call(this); });
}
beforeEach(() => {
  resetHarness();
  geo.w = 1000; geo.h = 120;
  overrides.set('read_stack_folder', ({ path }: { path: string }) => {
    const items = path === root ? rootItems() : [item(docs, 'inner.txt', 'file')];
    return { path, offset: 0, limit: items.length, total: items.length, hasMore: false, warnings: [], items, sessionId: 'hv' };
  });
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

const pathBox = () => screen.getByRole('textbox', { name: 'Current folder path' }) as HTMLInputElement;
const searchBox = () => screen.getByRole('textbox', { name: 'Search current folder' }) as HTMLInputElement;
const spreadGrid = () => screen.queryByRole('grid', { name: 'Folder items' });
const cells = () => [...document.querySelectorAll<HTMLElement>('.stack-spread-cell[data-stack-entry-path]')];
const cell = (name: string) => cells().find((c) => baseOf(c.getAttribute('data-stack-entry-path')!) === name)!;
const viewButton = (name: string) => screen.getByRole('button', { name }) as HTMLButtonElement;
const cards = () => [...document.querySelectorAll<HTMLElement>('.stack-spread-hovercard')];
const cardText = () => cards()[0]?.textContent ?? '';
const flush = async (ms = 0) => { await vi.advanceTimersByTimeAsync(ms); await svelteTick(); };

async function openSpread() {
  mockGeometry();
  overrides.set('get_stack_popup_request', () => ({ path: root, requestId: 'hover-open' }));
  render(StackPopupSurface);
  await waitFor(() => expect(pathBox().value).toBe(root));
  await fireEvent.click(viewButton('Spread view'));
  await waitFor(() => expect(cells().length).toBe(4));
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
}
async function enter(target: Element) {
  for (const type of ['pointerover', 'pointerenter', 'pointermove', 'mouseover', 'mouseenter', 'mousemove']) await fireEvent(target, new MouseEvent(type, { bubbles: type !== 'pointerenter' && type !== 'mouseenter', clientX: 20, clientY: 20 }));
  await svelteTick();
}
async function leave(target: Element, to: Element = document.body) {
  for (const type of ['pointerout', 'pointerleave', 'mouseout', 'mouseleave']) await fireEvent(target, new MouseEvent(type, { bubbles: !type.endsWith('leave'), relatedTarget: to }));
  await svelteTick();
}
async function hover(name: string) { await enter(cell(name)); await flush(500); }

it('no card until the open delay elapses; then exactly one card shows full name, type, size and modified', async () => {
  await openSpread();
  expect(cards()).toHaveLength(0);
  await enter(cell('alpha.txt'));
  await flush(499);
  expect(cards()).toHaveLength(0);
  await flush(1);
  expect(cards()).toHaveLength(1);
  const text = cardText();
  expect(text).toContain('alpha.txt');
  expect(text).toContain('Text Document');
  expect(text).toContain(formatStackSize(2048));
  expect(text).toContain(`Modified ${formatStackModified(MOD)}`);
});

it('card contract: aria-hidden, outside the grid, not focusable, pointer-events none, single shared element', async () => {
  await openSpread();
  await hover('alpha.txt');
  const card = cards()[0];
  expect(card.getAttribute('aria-hidden')).toBe('true');
  expect(spreadGrid()!.contains(card)).toBe(false);
  expect(card.closest('[role="grid"]')).toBeNull();
  expect(card.tabIndex).toBeLessThan(0);
  expect(card.querySelectorAll('a[href], button, input, select, textarea, [tabindex]:not([tabindex="-1"])')).toHaveLength(0);
  expect(getComputedStyle(card).pointerEvents).toBe('none');
  await leave(cell('alpha.txt'));
  await hover('beta.txt');
  expect(cards()).toHaveLength(1);
  expect(cells().every((c) => !c.contains(cards()[0]))).toBe(true);
});

it('folders omit the size line; files show it; large sizes use the shared formatter', async () => {
  await openSpread();
  await hover('docs');
  expect(cardText()).toContain('docs');
  expect(cardText()).toContain('File folder');
  expect(cardText()).not.toMatch(/\b\d+(\.\d+)? ?(B|KB|MB|GB)\b/);
  await leave(cell('docs'));
  await hover('beta.txt');
  expect(cardText()).toContain(formatStackSize(3 * 1024 * 1024));
});

it('missing modified date omits the Modified row; attribute labels show when present', async () => {
  await openSpread();
  await hover('secret.cfg');
  expect(cardText()).toContain('CFG File');
  expect(cardText()).not.toContain('Modified');
  expect(cardText()).toContain('Hidden');
  expect(cardText()).toContain('Read-only');
  await leave(cell('secret.cfg'));
  await hover('alpha.txt');
  expect(cardText()).not.toContain('Hidden');
  expect(cardText()).not.toContain('Read-only');
});

it('moving to another cell while open swaps the content to the new entry', async () => {
  await openSpread();
  await hover('alpha.txt');
  expect(cardText()).toContain('alpha.txt');
  await leave(cell('alpha.txt'), cell('beta.txt'));
  await enter(cell('beta.txt'));
  await flush(500);
  expect(cards()).toHaveLength(1);
  expect(cardText()).toContain('beta.txt');
  expect(cardText()).not.toContain('alpha.txt');
});

it('leaving before the delay elapses cancels the card', async () => {
  await openSpread();
  await enter(cell('alpha.txt'));
  await flush(300);
  await leave(cell('alpha.txt'));
  await flush(1000);
  expect(cards()).toHaveLength(0);
});

const dismissers: Array<[string, () => Promise<unknown>]> = [
  ['pointer leaves the cell', () => leave(cell('alpha.txt'))],
  ['pointerdown on the cell', () => fireEvent.pointerDown(cell('alpha.txt'), { button: 0 })],
  ['body scroll', () => fireEvent.scroll(document.querySelector('.stack-spread-body')!)],
  ['context menu', () => fireEvent.contextMenu(cell('alpha.txt'))],
  ['Escape keydown', () => fireEvent.keyDown(window, { key: 'Escape' })],
  ['filter text change', () => fireEvent.input(searchBox(), { target: { value: 'beta' } })]
];
for (const [label, act] of dismissers) {
  it(`hides when ${label}`, async () => {
    await openSpread();
    await hover('alpha.txt');
    expect(cards()).toHaveLength(1);
    await act();
    await flush(0);
    expect(cards()).toHaveLength(0);
    await flush(1000); // and does not reappear without a new hover
    expect(cards()).toHaveLength(0);
  });
}

it('hides when navigating into another folder', async () => {
  await openSpread();
  await hover('docs');
  expect(cards()).toHaveLength(1);
  await fireEvent.dblClick(cell('docs'));
  vi.useRealTimers();
  await waitFor(() => expect(pathBox().value).toBe(docs));
  expect(cards()).toHaveLength(0);
});

it('Escape with a card open hides the card', async () => {
  await openSpread();
  await hover('alpha.txt');
  await fireEvent.keyDown(window, { key: 'Escape' });
  await flush(0);
  expect(cards()).toHaveLength(0);
});

it('cells carry no native title (no double tooltip) yet keep their visible name text', async () => {
  await openSpread();
  for (const c of cells()) {
    expect(c.hasAttribute('title')).toBe(false);
    expect(c.querySelector('[title]')).toBeNull();
    expect(c.textContent).toContain(baseOf(c.getAttribute('data-stack-entry-path')!));
  }
});

it('Details view never renders the hover card and Spread card disappears when switching to Details', async () => {
  await openSpread();
  await hover('alpha.txt');
  vi.useRealTimers();
  await fireEvent.click(viewButton('Details view'));
  expect(cards()).toHaveLength(0);
  expect(document.querySelector('.stack-spread-hovercard')).toBeNull();
});

it('retained (aria-disabled) cells never open a hover card while the next folder is loading', async () => {
  await openSpread();
  vi.useRealTimers();
  const slow = deferred<unknown>();
  overrides.set('read_stack_folder', ({ path }: { path: string }) => (path === docs ? slow.promise : { path, offset: 0, limit: 4, total: 4, hasMore: false, warnings: [], items: rootItems() }));
  await fireEvent.dblClick(cell('docs'));
  await waitFor(() => expect(cells().length > 0 && cells().every((c) => c.getAttribute('aria-disabled') === 'true')).toBe(true));
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  await enter(cell('alpha.txt'));
  await flush(1000);
  expect(cards()).toHaveLength(0);
  vi.useRealTimers();
  slow.resolve({ path: docs, offset: 0, limit: 1, total: 1, hasMore: false, warnings: [], items: [item(docs, 'inner.txt', 'file')] });
});

it('no card opens while a pointer button is held over a cell (marquee/drag in progress)', async () => {
  await openSpread();
  const target = cell('alpha.txt');
  for (const type of ['pointerover', 'pointerenter', 'pointermove']) {
    await fireEvent(target, new MouseEvent(type, { bubbles: type !== 'pointerenter', clientX: 20, clientY: 20, buttons: 1 }));
  }
  await svelteTick();
  await flush(1000);
  expect(cards()).toHaveLength(0);
});

it('a window resize hides an open card', async () => {
  await openSpread();
  await hover('alpha.txt');
  expect(cards()).toHaveLength(1);
  window.dispatchEvent(new Event('resize'));
  await flush(0);
  expect(cards()).toHaveLength(0);
  await flush(1000);
  expect(cards()).toHaveLength(0);
});
