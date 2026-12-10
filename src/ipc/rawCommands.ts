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

/** Bytes of one `jsmap://` radar map resource (vector tile, TileJSON, glyphs or radar PNG); an empty body is a missing tile. */
export function weatherMapResource(url: string): Promise<ArrayBuffer | Uint8Array> {
  return invoke<ArrayBuffer | Uint8Array>(COMMAND_NAMES.weatherMapResource, { url });
}

/**
 * Bytes of one registered News image (thumbnail, article image or outlet favicon), by the opaque `imageId` a feed or article
 * carries (never a URL). Rust has already checked the type (jpeg, png, webp or gif; an icon only for a favicon) and the size;
 * the caller shows the bytes as a `blob:` URL (sniff the type from the magic bytes). Rejects with `notFound` for an unknown id.
 */
export function newsImage(imageId: string): Promise<ArrayBuffer | Uint8Array> {
  return invoke<ArrayBuffer | Uint8Array>(COMMAND_NAMES.newsImage, { imageId });
}

/** PNG bytes of one frozen monitor for the calling snip window. */
export function getSnipImage(args: SnipImageArgs): Promise<Uint8Array | ArrayBuffer> {
  return invoke<Uint8Array | ArrayBuffer>(COMMAND_NAMES.getSnipImage, { ...args });
}
