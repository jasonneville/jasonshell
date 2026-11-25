import { defaultShellSettings } from '../../../src/lib/settings';
import { taskGalleryLayout } from '../../../src/lib/taskGalleryLayout';
import { createFakeStateFeed } from '../../support/mockStateFeed';
type Handler = (event: { payload: any }) => unknown;
export class Channel<T = unknown> { onmessage: (message: T) => void = () => undefined; }
export const ledger: { name: string; args: any }[] = [];
const handlers = new Map<string, Set<Handler>>();
const params = new URLSearchParams(location.search);
export const settings = defaultShellSettings();
settings.ui.bottomBarHeightLogical = Number(params.get('height') ?? 32.4);
settings.ui.lockBottomBarHeight = params.get('unlocked') !== '1';
const iconUrl = 'http://icon.localhost/00000000000000000000000000000000';
export const rows = Array.from({ length: 6 }, (_, i) => ({ hwnd: String(501 + i), processId: i ? 502 : 501,
  processName: i ? 'Grouped editor' : 'Direct editor', title: i ? `Grouped document ${i}` : 'Direct — a very long document title for edge hover ticker continuity regression',
  iconUrl, isActive: i === 0, isMinimized: i === 1, activityState: i === 2 ? 'busy' : 'idle',
  attentionState: i === 0 ? 'requested' : 'idle', toastCount: i === 0 ? 1 : 0 }));
/** The bottom bar's window and launcher lists are Rust-owned feeds, served here as window `bottom-bar`. */
export const feed = createFakeStateFeed({ settings, 'taskbar-windows': { windows: rows }, 'taskbar-launchers': [] });
let sequence = 0;
let releaseActivation: (() => void) | null = null;
export const control = { deferActivation: false, release: () => { releaseActivation?.(); releaseActivation = null; } };
export async function listen(name: string, handler: Handler) {
  const set = handlers.get(name) ?? new Set<Handler>(); set.add(handler); handlers.set(name, set);
  return () => { set.delete(handler); };
}
export async function publish(name: string, payload: unknown) {
  await Promise.all([...handlers.get(name) ?? []].map(handler => handler({ payload })));
}
export async function emit(name: string, payload: unknown) { await publish(name, payload); }
export async function emitTo(_target: unknown, name: string, payload: unknown) { await publish(name, payload); }
export function getCurrentWindow() { return { label: 'bottom-bar', listen }; }
export async function invoke<T>(name: string, args: any = {}): Promise<T> {
  ledger.push({ name, args });
  switch (name) {
    case 'subscribe_state': case 'ack_state': case 'unsubscribe_state': return feed.invoke(name, args, 'bottom-bar') as T;
    case 'allocate_task_preview_request_id': return ++sequence as T;
    case 'show_task_gallery': return taskGalleryLayout(args.args.windows.length, innerWidth, innerHeight) as T;
    case 'activate_task_window':
      if (control.deferActivation) await new Promise<void>(resolve => { releaseActivation = resolve; });
      return undefined as T;
    case 'save_shell_bar_height': settings.ui.bottomBarHeightLogical = args.request.heightLogical; feed.publish('settings', structuredClone(settings)); return settings as T;
    case 'resize_shell_bar':
      document.getElementById('host')!.style.height = `${args.request.heightLogical}px`; return args.request as T;
    case 'hide_quick_launch_panel':
    case 'show_quick_launch_panel':
    case 'show_process_manager':
    case 'show_task_window_preview':
    case 'hide_task_window_preview':
    case 'hide_task_gallery':
    case 'request_taskbar_windows_refresh':
    case 'show_context_menu_overlay':
    case 'hide_context_menu_overlay':
    case 'report_shell_surface_runtime_metrics': return undefined as T;
    default: throw new Error(`Bottom-edge fixture refuses unexpected IPC: ${name}`);
  }
}
