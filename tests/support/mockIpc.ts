// Typed IPC mock factory shared by component tests (vitest) and browser fixtures (Vite pages).
//
// Contract seam: command names come from the generated inventory (`IPC_COMMANDS` <- src/ipc/bindings.ts) and
// every handler's RESULT is typed from the generated command signatures, so Rust-side shape drift fails
// `npm run check` instead of passing silently. Arguments stay a name-keyed record: tauri-specta emits
// positional parameters, and the wire payload is the keyed object the mock receives. Raw-response commands
// (`get_snip_image`) are not in the bindings and keep an `unknown` result.
import type { commands } from '../../src/ipc/bindings';
import { COMMAND_NAMES } from '../../src/ipc/bindings';
import { IPC_COMMANDS, type IpcCommandName } from '../../src/ipc/commands';

type Args = Record<string, unknown>;

type KeyByName = { [K in keyof typeof COMMAND_NAMES as (typeof COMMAND_NAMES)[K]]: K };
type GeneratedResult<N extends IpcCommandName> = N extends keyof KeyByName
  ? KeyByName[N] extends keyof typeof commands
    ? Awaited<ReturnType<(typeof commands)[KeyByName[N]]>>
    : unknown
  : unknown;

/** Mock fixtures stay minimal: shape and types are checked, completeness is not. */
export type DeepPartial<T> = T extends readonly (infer U)[] ? DeepPartial<U>[] : T extends object ? { [K in keyof T]?: DeepPartial<T[K]> } : T;

/** Per-command argument/result types: results come from the generated bindings. */
export type CommandTypes = { [K in IpcCommandName]: { args: Args; result: DeepPartial<GeneratedResult<K>> } };

export type CommandArgs<K extends IpcCommandName> = CommandTypes[K]['args'];
export type CommandResult<K extends IpcCommandName> = CommandTypes[K]['result'];
export type CommandHandler<K extends IpcCommandName> = (args: CommandArgs<K>) => CommandResult<K> | Promise<CommandResult<K>>;
export type CommandHandlers = { [K in IpcCommandName]?: CommandHandler<K> };

export interface IpcCall { command: string; args: Args }

export interface MockIpcOptions {
  /** Throw for known commands without a handler (default true): unexpected IPC is a test failure. */
  strict?: boolean;
}

const KNOWN_COMMANDS = new Set<string>(Object.values(IPC_COMMANDS));

export function isKnownCommand(command: string): command is IpcCommandName {
  return KNOWN_COMMANDS.has(command);
}

export function createMockIpc(initial: CommandHandlers = {}, { strict = true }: MockIpcOptions = {}) {
  const handlers = new Map<string, (args: Args) => unknown>();
  const calls: IpcCall[] = [];

  function on<K extends IpcCommandName>(command: K, handler: CommandHandler<K>) {
    if (!isKnownCommand(command)) throw new Error(`Unknown IPC command registered in a test: ${String(command)}`);
    handlers.set(command, handler as (args: Args) => unknown);
    return api;
  }
  async function invoke(command: string, args: Args = {}): Promise<unknown> {
    calls.push({ command, args });
    if (!isKnownCommand(command)) throw new Error(`Unknown IPC command invoked: ${command} (not in IPC_COMMANDS)`);
    const handler = handlers.get(command);
    if (!handler) {
      if (strict) throw new Error(`Unhandled IPC command: ${command}`);
      return undefined;
    }
    return handler(args);
  }

  const api = {
    invoke,
    on,
    calls,
    callsOf: (command: IpcCommandName) => calls.filter((call) => call.command === command),
    argsOf: (command: IpcCommandName) => calls.filter((call) => call.command === command).map((call) => call.args),
    reset() { calls.length = 0; },
  };
  for (const [command, handler] of Object.entries(initial)) {
    on(command as IpcCommandName, handler as CommandHandler<IpcCommandName>);
  }
  return api;
}

export type MockIpc = ReturnType<typeof createMockIpc>;

/** Minimal event bus matching the subset of @tauri-apps/api/event the surfaces use. */
export function createMockEvents() {
  const listeners = new Map<string, Set<(event: { payload: unknown }) => void>>();
  async function listen(event: string, handler: (event: { payload: unknown }) => void) {
    const set = listeners.get(event) ?? new Set();
    set.add(handler);
    listeners.set(event, set);
    return () => { set.delete(handler); };
  }
  async function emit(event: string, payload?: unknown) {
    for (const handler of [...(listeners.get(event) ?? [])]) handler({ payload });
  }
  return {
    listen,
    emit,
    emitTo: async (_target: unknown, event: string, payload?: unknown) => emit(event, payload),
    listenerCount: (event: string) => listeners.get(event)?.size ?? 0,
    clear() { listeners.clear(); },
  };
}

export type MockEvents = ReturnType<typeof createMockEvents>;
