// Commands whose result is a raw `tauri::ipc::Response` (binary bytes). tauri 2.10 has no specta type for
// it, so these stay registered in the invoke handler but are left out of bindings.ts
// (`raw_response` in src-tauri/ipc/commands.json). Their signatures are written by hand, here only.
import { COMMAND_NAMES } from './bindings.js';
import { invoke } from './invoke.js';

export interface SnipImageArgs {
  generation: string;
  captureId: string;
  monitorId: string;
}

/** PNG bytes of one frozen monitor for the calling snip window. */
export function getSnipImage(args: SnipImageArgs): Promise<Uint8Array | ArrayBuffer> {
  return invoke<Uint8Array | ArrayBuffer>(COMMAND_NAMES.getSnipImage, { ...args });
}
