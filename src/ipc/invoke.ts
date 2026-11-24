// The one place that talks to Tauri's `invoke`. Direct `@tauri-apps/api/core` imports are banned
// everywhere else (structured guard in tests/ipcContracts.test.mjs); the generated `bindings.ts`
// reaches this file instead of the raw import.
//
// Responsibilities:
//  - turn every rejection into a typed `IpcError` (`code`, bare `message`),
//  - normalize legacy string/Error rejections (older native paths) to code `internal`,
//  - record sampled round-trip and argument-size metrics without allocating on the fast path.
import { invoke as tauriInvoke, type Channel, type InvokeArgs, type InvokeOptions } from '@tauri-apps/api/core';

export type { Channel, InvokeArgs, InvokeOptions };

export const IPC_ERROR_CODES = [
  'stale', 'unauthorized', 'notFound', 'busy', 'invalid', 'cancelled', 'timeout', 'io', 'unavailable', 'internal'
] as const;
export type IpcErrorCode = (typeof IPC_ERROR_CODES)[number];

const CODES: ReadonlySet<string> = new Set(IPC_ERROR_CODES);

export class IpcError extends Error {
  readonly code: IpcErrorCode;
  readonly details?: Record<string, string>;
  constructor(code: IpcErrorCode, message: string, details?: Record<string, string>) {
    super(message);
    this.name = 'IpcError';
    this.code = code;
    if (details) this.details = details;
  }
  /** UI code interpolates errors with `String(error)`; keep that text the bare message. */
  override toString(): string {
    return this.message;
  }
}

export function isIpcError(value: unknown): value is IpcError {
  return value instanceof IpcError;
}

/** True for an `IpcError` carrying one of the given codes (never inspects message text). */
export function hasIpcCode(value: unknown, ...codes: IpcErrorCode[]): boolean {
  return value instanceof IpcError && codes.includes(value.code);
}

function isWireError(value: unknown): value is { code: IpcErrorCode; message: string; details?: Record<string, string> } {
  if (!value || typeof value !== 'object') return false;
  const record = value as Record<string, unknown>;
  return typeof record.code === 'string' && CODES.has(record.code) && typeof record.message === 'string';
}

/** Normalizes whatever `invoke` rejected with (wire `IpcError`, legacy string, Error). */
export function toIpcError(raw: unknown): IpcError {
  if (raw instanceof IpcError) return raw;
  if (isWireError(raw)) {
    const details = raw.details && typeof raw.details === 'object' ? raw.details : undefined;
    return new IpcError(raw.code, raw.message, details);
  }
  if (typeof raw === 'string') return new IpcError('internal', raw);
  if (raw instanceof Error) return new IpcError('internal', raw.message);
  return new IpcError('internal', raw === undefined || raw === null ? 'Unknown error' : String(raw));
}

export interface IpcCommandMetrics {
  calls: number;
  sampled: number;
  errors: number;
  totalMs: number;
  maxMs: number;
  maxArgBytes: number;
}

const SAMPLE_EVERY = 16;
const metrics = new Map<string, IpcCommandMetrics>();
let counter = 0;

function entry(command: string): IpcCommandMetrics {
  let current = metrics.get(command);
  if (!current) {
    current = { calls: 0, sampled: 0, errors: 0, totalMs: 0, maxMs: 0, maxArgBytes: 0 };
    metrics.set(command, current);
  }
  return current;
}

function argBytes(args: InvokeArgs | undefined): number {
  if (args === undefined) return 0;
  try {
    if (args instanceof ArrayBuffer) return args.byteLength;
    if (ArrayBuffer.isView(args)) return args.byteLength;
    return JSON.stringify(args)?.length ?? 0;
  } catch {
    return 0;
  }
}

function now(): number {
  return typeof performance !== 'undefined' ? performance.now() : Date.now();
}

/** Cheap snapshot for diagnostics; the data never contains argument values. */
export function snapshotIpcMetrics(): Record<string, IpcCommandMetrics> {
  return Object.fromEntries([...metrics].map(([command, value]) => [command, { ...value }]));
}

export function resetIpcMetrics(): void {
  metrics.clear();
  counter = 0;
}

/**
 * Calls a native command. Rejects with an {@link IpcError}; the command's argument
 * values are never recorded, only their serialized size on sampled calls.
 *
 * Deliberately not an `async` function: a plain `.then` adds the one microtask turn error
 * normalization needs, no more, so callers keep their native settlement ordering.
 */
export function invoke<T>(command: string, args?: InvokeArgs, options?: InvokeOptions): Promise<T> {
  const stats = entry(command);
  stats.calls += 1;
  counter += 1;
  const sampled = counter % SAMPLE_EVERY === 0;
  const started = sampled ? now() : 0;
  let call: Promise<T>;
  try {
    // Forward only what the caller passed: tauri's own `invoke(cmd)` signature stays observable to test doubles.
    call = options !== undefined
      ? tauriInvoke<T>(command, args, options)
      : args !== undefined
        ? tauriInvoke<T>(command, args)
        : tauriInvoke<T>(command);
  } catch (raw) {
    stats.errors += 1;
    return Promise.reject(toIpcError(raw));
  }
  return call.then(
    (result) => {
      if (sampled) record(stats, started, args);
      return result;
    },
    (raw: unknown) => {
      stats.errors += 1;
      if (sampled) record(stats, started, args);
      throw toIpcError(raw);
    }
  );
}

function record(stats: IpcCommandMetrics, started: number, args: InvokeArgs | undefined): void {
  const elapsed = now() - started;
  stats.sampled += 1;
  stats.totalMs += elapsed;
  if (elapsed > stats.maxMs) stats.maxMs = elapsed;
  const bytes = argBytes(args);
  if (bytes > stats.maxArgBytes) stats.maxArgBytes = bytes;
}
