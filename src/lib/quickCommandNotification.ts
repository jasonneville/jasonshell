import { invoke, type Channel } from '../ipc/invoke.js';
import { IPC_COMMANDS } from '../ipc/commands.js';

export type QuickCommandBanner = { id: string; label: string; status: 'success' | 'failure' };
export type QuickCommandBannerAction = 'open' | 'dismiss' | 'pause' | 'resume';
/** `focusInputs`: open the command's inputs form (a reveal; `runId` is empty then). */
export type QuickCommandRunTarget = { commandId: string; runId: string; focusInputs?: boolean };

export function getQuickCommandNotification(options?: { channel?: Channel<null>; renderedId?: string }): Promise<QuickCommandBanner | null> {
  return invoke(IPC_COMMANDS.getQuickCommandNotification, options);
}

export function actOnQuickCommandNotification(id: string, action: QuickCommandBannerAction): Promise<void> {
  return invoke(IPC_COMMANDS.actOnQuickCommandNotification, { id, action });
}

export function takeQuickCommandNotificationTarget(): Promise<QuickCommandRunTarget | null> {
  return invoke(IPC_COMMANDS.takeQuickCommandNotificationTarget);
}
