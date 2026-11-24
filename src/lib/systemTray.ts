import { invoke } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';
import { sanitizeIconUrl } from '../ipc/iconUrl.js';

export type SystemTrayMouseButton = 'left' | 'right';

export interface SystemTrayIconSnapshot {
  id: string;
  commandId: number;
  index: number;
  label: string;
  iconUrl: string;
  hasNativeIcon?: boolean;
}

export interface InvokeSystemTrayIconRequest {
  id: string;
  button: SystemTrayMouseButton;
}

export function normalizeTrayIcons(icons: SystemTrayIconSnapshot[]) {
  const seen = new Set<string>();
  const normalized: SystemTrayIconSnapshot[] = [];
  for (const icon of icons) {
    if (!icon.id || seen.has(icon.id)) {
      continue;
    }
    seen.add(icon.id);
    normalized.push({
      ...icon,
      label: icon.label?.trim() || `Notification area icon ${icon.index + 1}`,
      iconUrl: sanitizeIconUrl(icon.iconUrl),
      hasNativeIcon: Boolean(icon.hasNativeIcon && sanitizeIconUrl(icon.iconUrl))
    });
  }
  return normalized;
}

export function trayClickRequest(id: string, button: SystemTrayMouseButton): InvokeSystemTrayIconRequest {
  return { id, button };
}

export async function listSystemTrayIcons() {
  return normalizeTrayIcons(await invoke<SystemTrayIconSnapshot[]>(IPC_COMMANDS.listSystemTrayIcons));
}

export async function invokeSystemTrayIcon(request: InvokeSystemTrayIconRequest) {
  await invoke(IPC_COMMANDS.invokeSystemTrayIcon, { request });
}
