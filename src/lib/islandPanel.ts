import type { ResizeIslandPanelRequest } from '../ipc/bindings.js';
import { IPC_COMMANDS } from '../ipc/commands.js';
import { invoke } from '../ipc/invoke.js';

/**
 * Ask Rust to size the `island-panel` window (logical WINDOW px, 380..760 x 600..900). Rust keeps the top edge under the
 * bar, re-centres the window on the pill and, with `commit: true`, saves the size in the `islandPanel` UI-state section.
 * A rejection (out of range, no panel) reaches the caller.
 */
export function resizeIslandPanel(request: ResizeIslandPanelRequest): Promise<void> {
  return invoke(IPC_COMMANDS.resizeIslandPanel, { request });
}
