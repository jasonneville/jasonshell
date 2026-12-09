import { IPC_COMMANDS } from '../ipc/commands.js';
import { invoke } from '../ipc/invoke.js';

/**
 * Ask Rust to hide the `island-panel` window (Escape in the panel). Moving and resizing go through the shared
 * `set_panel_geometry` wrapper (src/lib/panelGeometryIpc.ts). A rejection reaches the caller.
 */
export function hideIslandPanel(): Promise<void> {
  return invoke(IPC_COMMANDS.hideIslandPanel);
}
