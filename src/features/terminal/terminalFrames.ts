/**
 * Wire format of the terminal output Channel (see `src-tauri/src/stack_popup/terminal_stream.rs`).
 *
 * Every Channel message is one raw frame:
 *
 *   0x01 OUTPUT  [tag][offset u64 LE][bytes...]    bytes occupy stream positions offset..offset+len
 *   0x02 GAP     [tag][offset u64 LE][lost u64 LE] positions offset..offset+lost were dropped
 *   0x03 CWD     [tag][utf-8 working directory]
 *   0x04 CLOSED  [tag][utf-8 reason]               sent once, after the final OUTPUT
 *
 * Tauri delivers a raw body as an `ArrayBuffer` (bodies under 1 KiB are evaluated inline as
 * `new Uint8Array([...]).buffer`, larger ones are fetched); `toBytes` also accepts a typed array or a
 * number array so a different delivery path cannot break the pane.
 */
export const FRAME_OUTPUT = 0x01;
export const FRAME_GAP = 0x02;
export const FRAME_CWD = 0x03;
export const FRAME_CLOSED = 0x04;

export type TerminalFrame =
  | { kind: 'output'; offset: number; bytes: Uint8Array }
  | { kind: 'gap'; offset: number; lost: number }
  | { kind: 'cwd'; cwd: string }
  | { kind: 'closed'; reason: string };

export function toBytes(payload: unknown): Uint8Array | null {
  if (payload instanceof Uint8Array) return payload;
  if (payload instanceof ArrayBuffer) return new Uint8Array(payload);
  if (ArrayBuffer.isView(payload)) return new Uint8Array(payload.buffer, payload.byteOffset, payload.byteLength);
  if (Array.isArray(payload) && payload.every((value) => Number.isInteger(value) && value >= 0 && value <= 255)) {
    return Uint8Array.from(payload as number[]);
  }
  return null;
}

function readOffset(view: DataView, at: number): number | null {
  if (view.byteLength < at + 8) return null;
  const value = view.getBigUint64(at, true);
  return value <= BigInt(Number.MAX_SAFE_INTEGER) ? Number(value) : null;
}

/** Decodes one Channel message. Returns null for anything that is not a well-formed frame. */
export function parseTerminalFrame(payload: unknown): TerminalFrame | null {
  const bytes = toBytes(payload);
  if (!bytes || bytes.length === 0) return null;
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  switch (bytes[0]) {
    case FRAME_OUTPUT: {
      const offset = readOffset(view, 1);
      return offset === null ? null : { kind: 'output', offset, bytes: bytes.subarray(9) };
    }
    case FRAME_GAP: {
      const offset = readOffset(view, 1);
      const lost = readOffset(view, 9);
      return offset === null || lost === null ? null : { kind: 'gap', offset, lost };
    }
    case FRAME_CWD:
      return { kind: 'cwd', cwd: new TextDecoder().decode(bytes.subarray(1)) };
    case FRAME_CLOSED:
      return { kind: 'closed', reason: new TextDecoder().decode(bytes.subarray(1)) };
    default:
      return null;
  }
}

/** Test and tooling helper: the inverse of `parseTerminalFrame`. */
export function encodeTerminalFrame(frame: TerminalFrame): Uint8Array {
  const text = new TextEncoder();
  switch (frame.kind) {
    case 'output': {
      const out = new Uint8Array(9 + frame.bytes.length);
      out[0] = FRAME_OUTPUT;
      new DataView(out.buffer).setBigUint64(1, BigInt(frame.offset), true);
      out.set(frame.bytes, 9);
      return out;
    }
    case 'gap': {
      const out = new Uint8Array(17);
      out[0] = FRAME_GAP;
      const view = new DataView(out.buffer);
      view.setBigUint64(1, BigInt(frame.offset), true);
      view.setBigUint64(9, BigInt(frame.lost), true);
      return out;
    }
    case 'cwd':
    case 'closed': {
      const body = text.encode(frame.kind === 'cwd' ? frame.cwd : frame.reason);
      const out = new Uint8Array(1 + body.length);
      out[0] = frame.kind === 'cwd' ? FRAME_CWD : FRAME_CLOSED;
      out.set(body, 1);
      return out;
    }
  }
}
