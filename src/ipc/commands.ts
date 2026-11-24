// Command names come from the generated inventory (src/ipc/bindings.ts <- src-tauri/ipc/commands.json).
// `IPC_COMMANDS` keeps its historical shape (camelCase key -> snake_case Rust name) for wrappers and mocks.
import { COMMAND_NAMES, type CommandName } from './bindings.js';

export const IPC_COMMANDS = COMMAND_NAMES;

export type IpcCommandName = CommandName;

export type {
  CopySpeechHistoryTranscriptRequest,
  StartSpeechCaptureRequest,
  StartSpeechCaptureResponse,
  StopSpeechCaptureRequest
} from './bindings.js';
