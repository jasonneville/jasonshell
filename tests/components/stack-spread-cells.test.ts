import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { baseOf, overrides, resetHarness, root, setFolder } from '../support/stackSurfaceHarness';

vi.mock('@tauri-apps/api/core', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/event', async () => import('../support/stackSurfaceHarness'));
vi.mock('@tauri-apps/api/window', async () => import('../support/stackSurfaceHarness'));

import StackPopupSurface from '../../src/components/StackPopupSurface.svelte';

// Spread cell content: long-name middle ellipsis (title keeps the full name, extension stays visible) and git mark.
const LONG = 'quarterly-financial-report-final-v2.xlsx';
beforeEach(() => {
  resetHarness();
  setFolder(root, [['short.txt', 'file'], [LONG, 'file'], ['dirty.txt', 'file']]);
  vi.stubGlobal('ResizeObserver', class { observe() {} unobserve() {} disconnect() {} });
});
afterEach(() => vi.unstubAllGlobals());

const rect = HTMLElement.prototype.getBoundingClientRect;
function geometry() {
  const M = '[data-stack-view-host], .stack-spread-body, .details-body';
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
    return this.matches(M) ? { x: 0, y: 0, top: 0, left: 0, right: 1000, bottom: 120, width: 1000, height: 120, toJSON: () => ({}) } : rect.call(this);
  });
  const ch = Object.getOwnPropertyDescriptor(Element.prototype, 'clientHeight')!.get!;
  const cw = Object.getOwnPropertyDescriptor(Element.prototype, 'clientWidth')!.get!;
  vi.spyOn(Element.prototype, 'clientHeight', 'get').mockImplementation(function (this: Element) { return this.matches(M) ? 120 : ch.call(this); });
  vi.spyOn(Element.prototype, 'clientWidth', 'get').mockImplementation(function (this: Element) { return this.matches(M) ? 1000 : cw.call(this); });
}
async function openSpread() {
  geometry();
  overrides.set('get_stack_popup_request', () => ({ path: root, requestId: 'cells' }));
  render(StackPopupSurface);
  await waitFor(() => expect((screen.getByRole('textbox', { name: 'Current folder path' }) as HTMLInputElement).value).toBe(root));
  await fireEvent.click(await screen.findByRole('button', { name: 'Spread view' }));
  await waitFor(() => expect(document.querySelectorAll('.stack-spread-cell').length).toBe(3));
}
const cell = (name: string) => [...document.querySelectorAll<HTMLElement>('.stack-spread-cell')].find((c) => baseOf(c.dataset.stackEntryPath!) === name)!;

it('long names: hover card shows the full name (no native title), extension stays in a separate tail piece, text content is not lost', async () => {
  await openSpread();
  const long = cell(LONG);
  expect(long.hasAttribute('title')).toBe(false);
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
  try {
    for (const type of ['pointerover', 'pointerenter', 'mouseover', 'mouseenter']) long.dispatchEvent(new MouseEvent(type, { bubbles: !type.endsWith('enter'), clientX: 10, clientY: 10 }));
    await vi.advanceTimersByTimeAsync(500);
    await tick();
    expect(document.querySelector('.stack-spread-hovercard')?.textContent).toContain(LONG);
  } finally { vi.useRealTimers(); }
  const tail = long.querySelector('.stack-spread-name-tail');
  expect(tail, 'ellipsis tail element').not.toBeNull();
  expect(tail!.textContent).toContain('.xlsx');
  const head = long.querySelector('.stack-spread-name-head')!.textContent ?? '';
  expect((head + tail!.textContent).replace(/…/g, '')).toBe(LONG);
  expect(head.length).toBeGreaterThan(0);
  // short names are not split
  expect(cell('short.txt').querySelector('.stack-spread-name-tail')).toBeNull();
});

it('git status mark: modified file shows a badge with label and data-git-status; clean files show none', async () => {
  const repo = root;
  overrides.set('get_stack_git_context', () => ({ repositoryRoot: repo, gitDir: `${repo}\\.git`, canonicalPath: repo }));
  const status = { repositoryRoot: repo, branch: 'main', modified: 1, added: 0, deleted: 0, untracked: 0, conflicts: 0, entries: [{ path: `${root}\\dirty.txt`, relativePath: 'dirty.txt', status: 'modified', staged: false, unstaged: true }] };
  overrides.set('get_stack_git_summary', () => status);
  overrides.set('get_stack_git_status', () => status);
  overrides.set('get_stack_git_metadata', () => ({ repositoryRoot: repo, gitDir: `${repo}\\.git`, remoteRepositoryUrl: null, ahead: null, behind: null }));
  await openSpread();
  await waitFor(() => expect(cell('dirty.txt').getAttribute('data-git-status')).toBe('modified'));
  const badge = cell('dirty.txt').querySelector('.git-status-badge')!;
  expect(badge.getAttribute('aria-label')).toMatch(/modified/i);
  expect(cell('short.txt').getAttribute('data-git-status')).toBeNull();
  expect(cell('short.txt').querySelector('.git-status-badge')).toBeNull();
  await fireEvent.click(cell('dirty.txt'));
  expect(document.querySelector('.stack-spread-inspector')!.textContent).toMatch(/modified in git/i);
});
