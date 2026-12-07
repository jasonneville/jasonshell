import { fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { tick } from 'svelte';
import { beforeEach, expect, it, vi } from 'vitest';

// DOM/IPC evidence only. No native shell, HWND dispatch, or visual rendering claims.
const bridge = vi.hoisted(() => ({
  handlers: new Map<string, (event: { payload: unknown }) => unknown>(),
  invoke: vi.fn(), emit: vi.fn()
}));
vi.mock('@tauri-apps/api/core', async () => {
  const { relayAwareInvoke } = await import('../support/relayBridge');
  return { invoke: relayAwareInvoke(bridge.invoke, (_target, event, payload) => (payload === undefined ? bridge.emit(event) : bridge.emit(event, payload))) };
});
vi.mock('@tauri-apps/api/event', () => ({
  listen: async (name: string, handler: (event: { payload: unknown }) => unknown) => {
    bridge.handlers.set(name, handler);
    return () => bridge.handlers.delete(name);
  },
  emit: bridge.emit, emitTo: bridge.emit
}));

import TaskPreviewSurface from '../../src/components/TaskPreviewSurface.svelte';
import type { TaskPreviewPayload } from '../../src/lib/taskbarPreview';
import { TASK_PREVIEW_HIDE_REQUEST_EVENT, TASK_PREVIEW_HOVER_ENTER_EVENT } from '../../src/lib/taskbarUi';

const base: TaskPreviewPayload = {
  hwnd: '1234', title: 'JasonShell — Editor', processName: 'editor.exe',
  iconUrl: '', isMinimized: false,
  previewSource: 'captured-image', imageUrl: 'data:image/png;base64,capture'
};
async function publish(overrides: Partial<TaskPreviewPayload> = {}) {
  await bridge.handlers.get('task-preview:update')?.({ payload: { ...base, ...overrides } });
  await tick();
}
async function open(overrides: Partial<TaskPreviewPayload> = {}) {
  const view = render(TaskPreviewSurface);
  await waitFor(() => expect(bridge.handlers.has('task-preview:update')).toBe(true));
  await publish(overrides);
  return view;
}
function calls(command: string) { return bridge.invoke.mock.calls.filter(([name]) => name === command); }
function activation() { return screen.getByRole('button', { name: /^Activate / }); }
beforeEach(() => {
  bridge.handlers.clear(); bridge.invoke.mockReset(); bridge.emit.mockReset();
  bridge.invoke.mockResolvedValue(undefined); bridge.emit.mockResolvedValue(undefined);
});

it('renders title/process hierarchy, process fallback, and full long labels for CSS truncation', async () => {
  const { container } = await open();
  expect(container.querySelector('.preview-title')?.textContent).toBe(base.title);
  expect(container.querySelector('.preview-process')?.textContent).toBe(base.processName);
  await publish({ title: '' });
  expect(container.querySelector('.preview-title')?.textContent).toBe(base.processName);
  expect(container.querySelector('.preview-process')).toBeNull();
  expect(activation().getAttribute('aria-label')).toBe(`Activate ${base.processName}`);
  await publish({ title: base.processName });
  expect(container.querySelector('.preview-process')).toBeNull();
  const title = 'Very long document title '.repeat(30);
  const processName = 'long-process-name'.repeat(20);
  await publish({ title, processName });
  expect(container.querySelector('.preview-title')?.textContent).toBe(title);
  expect(container.querySelector('.preview-process')?.textContent).toBe(processName);
  expect(activation().getAttribute('aria-label')).toBe(`Activate ${title}`);
  expect(screen.getByRole('button', { name: 'Close previewed window' }).parentElement).toBe(activation().parentElement);
});

it.each([
  { previewSource: 'native-dwm-thumbnail' as const, nativeLiveThumbnailActive: false },
  { previewSource: 'captured-image' as const, nativeLiveThumbnailActive: true }
])('native source/flag takes precedence over capture and error: %j', async (native) => {
  const { container } = await open({ ...native, error: 'Capture failed' });
  expect(activation().classList.contains('preview-surface-native')).toBe(true);
  expect(container.querySelector('.preview-frame-native')?.getAttribute('aria-hidden')).toBe('true');
  expect(container.querySelector('.preview-image')).toBeNull();
  expect(container.querySelector('.preview-empty')).toBeNull();
  await publish();
  expect(activation().classList.contains('preview-surface-native')).toBe(false);
  expect(screen.getByRole('img', { name: `Preview of ${base.title}` }).getAttribute('src')).toBe(base.imageUrl);
});

it('unavailable payload keeps actions and error/fallback text; native hide clears and disables them', async () => {
  const { container } = await open({ previewSource: 'unavailable', imageUrl: null, error: 'Capture denied' });
  expect(container.querySelector('.preview-empty')?.textContent).toContain('Capture denied');
  expect(activation().getAttribute('aria-disabled')).toBe('false');
  await publish({ previewSource: 'unavailable', imageUrl: null });
  expect(container.querySelector('.preview-empty')?.textContent).toContain('Preview unavailable');
  await bridge.handlers.get('task-preview:hide')?.({ payload: null });
  await tick();
  const unavailable = screen.getByRole('button', { name: 'Task preview unavailable' });
  expect(unavailable.getAttribute('aria-disabled')).toBe('true');
  expect(screen.queryByRole('button', { name: 'Close previewed window' })).toBeNull();
  await fireEvent.click(unavailable);
  await fireEvent.keyDown(unavailable, { key: 'Enter' });
  expect(bridge.invoke).not.toHaveBeenCalled();
});

// C8: the preview body restores/focuses like a tile click on a non-active window; it never maximizes.
it.each(['click', 'Enter', ' '] as const)('%s activates (restores) the exact HWND without maximizing, then refreshes and hides preview', async (gesture) => {
  await open();
  if (gesture === 'click') await fireEvent.click(activation());
  else await fireEvent.keyDown(activation(), { key: gesture });
  await waitFor(() => expect(calls('activate_task_window')).toEqual([['activate_task_window', { hwnd: base.hwnd, minimizeIfActive: false }]]));
  expect(calls('maximize_task_window')).toHaveLength(0);
  await waitFor(() => expect(bridge.emit.mock.calls).toEqual([
    [TASK_PREVIEW_HIDE_REQUEST_EVENT, { mode: 'immediate', preserveGallery: false }]
  ]));
  expect(calls('request_taskbar_windows_refresh')).toHaveLength(1);
  expect(screen.queryByRole('button', { name: /^Activate / })).toBeNull();
  expect(calls('close_task_window')).toHaveLength(0);
});

it.each([null, 'gallery-session'] as const)('close preserves gallery only for nonce %s and never activates', async (galleryNonce) => {
  await open({ galleryNonce });
  const close = screen.getByRole('button', { name: 'Close previewed window' });
  expect(activation().contains(close)).toBe(false);
  await fireEvent.click(close);
  const command = galleryNonce ? 'close_task_gallery_previewed_window' : 'close_task_window';
  await waitFor(() => expect(bridge.invoke.mock.calls).toEqual([
    [command, galleryNonce ? { args: { nonce: galleryNonce, hwnd: base.hwnd } } : { hwnd: base.hwnd }],
    ['request_taskbar_windows_refresh']
  ]));
  await waitFor(() => expect(bridge.emit.mock.calls).toEqual([
    [TASK_PREVIEW_HIDE_REQUEST_EVENT, { mode: 'immediate', preserveGallery: Boolean(galleryNonce) }]
  ]));
  expect(calls('request_taskbar_windows_refresh')).toHaveLength(1);
  expect(calls('maximize_task_window')).toHaveLength(0);
  expect(calls('hide_task_gallery')).toHaveLength(0);
});

it('pointer entry retains hover; moving to sibling close does not schedule hide, leaving root does', async () => {
  await open();
  const root = screen.getByRole('group', { name: 'Task preview' });
  await fireEvent.pointerEnter(root);
  expect(bridge.emit).toHaveBeenCalledWith(TASK_PREVIEW_HOVER_ENTER_EVENT, { source: 'preview' });
  bridge.emit.mockClear();
  // jsdom lacks PointerEvent; a MouseEvent with the same event name preserves relatedTarget.
  fireEvent(root, new MouseEvent('pointerleave', { relatedTarget: screen.getByRole('button', { name: 'Close previewed window' }) }));
  await tick();
  expect(bridge.emit).not.toHaveBeenCalled();
  fireEvent(root, new MouseEvent('pointerleave', { relatedTarget: document.body }));
  await waitFor(() => expect(bridge.emit).toHaveBeenCalledWith(TASK_PREVIEW_HIDE_REQUEST_EVENT, { mode: 'schedule', preserveGallery: false }));
  expect(activation()).toBeTruthy();
});

it.each(['activate', 'close'] as const)('%s rejection keeps preview actionable without refresh or hide', async (action) => {
  await open({ galleryNonce: 'gallery-session' });
  bridge.invoke.mockRejectedValue(new Error('Denied'));
  const errors = vi.spyOn(console, 'error').mockImplementation(() => {});
  await fireEvent.click(action === 'activate' ? activation() : screen.getByRole('button', { name: 'Close previewed window' }));
  await waitFor(() => expect(errors).toHaveBeenCalledOnce());
  expect(bridge.emit).not.toHaveBeenCalled();
  expect(activation()).toBeTruthy();
  expect(screen.getByRole('button', { name: 'Close previewed window' })).toBeTruthy();
});

it('renders decorative application icon, omits blank/broken icons, and resets on replacement payload', async () => {
  const iconUrl = 'http://icon.localhost/44444444444444444444444444444444';
  const { container } = await open({ iconUrl });
  const icon = container.querySelector<HTMLImageElement>('.preview-header img');
  expect(icon).not.toBeNull();
  expect(icon?.getAttribute('src')).toBe(iconUrl);
  expect(icon?.getAttribute('alt')).toBe('');
  expect(screen.queryByRole('img', { name: /app-icon/i })).toBeNull();
  await fireEvent.error(icon!);
  expect(container.querySelector('.preview-header img')).toBeNull();
  await publish({ iconUrl: 'http://icon.localhost/55555555555555555555555555555555' });
  expect(container.querySelector('.preview-header img')?.getAttribute('src')).toBe('http://icon.localhost/55555555555555555555555555555555');
  await publish({ iconUrl: '   ' });
  expect(container.querySelector('.preview-header img')).toBeNull();
  await publish({ iconUrl: '' });
  expect(container.querySelector('.preview-header img')).toBeNull();
});

it('ignores unrelated keys and removes update/hide subscriptions on unmount', async () => {
  const view = await open();
  await fireEvent.keyDown(activation(), { key: 'Escape' });
  expect(bridge.invoke).not.toHaveBeenCalled();
  expect(bridge.emit).not.toHaveBeenCalled();
  view.unmount();
  expect(bridge.handlers.size).toBe(0);
});
