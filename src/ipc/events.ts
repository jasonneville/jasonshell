// Event names come from the generated inventory (src/ipc/bindings.ts <- src-tauri/src/contracts.rs `events`).
// `IPC_EVENTS` keeps its historical keys for wrappers and mocks; `standardHotkeyCapture` is the one old
// key that differs from the generated one (`standardHotkeysCapture`).
import { EVENTS } from './bindings.js';

export { EVENTS };
export type { EventName, EventPayloads } from './bindings.js';

export const IPC_EVENTS = {
  ...EVENTS,
  standardHotkeyCapture: EVENTS.standardHotkeysCapture
} as const;

export type IpcEventName = (typeof IPC_EVENTS)[keyof typeof IPC_EVENTS];

export interface StackFileOperationProgress {
  operationId: string;
  operation: 'paste' | 'delete' | 'extract';
  phase: 'planning' | 'copying' | 'moving' | 'deleting' | 'extracting' | 'refreshing' | 'completed' | 'failed';
  determinate: boolean;
  startedAt: number;
  updatedAt: number;
  elapsedMs: number;
  currentPath?: string;
  totalFiles?: number;
  completedFiles?: number;
  totalBytes?: number;
  completedBytes?: number;
  totalItems?: number;
  completedItems?: number;
  message?: string;
  error?: string;
}

export type { SpeechSessionNonce, SpeechStatusKind } from './bindings.js';
import type { SpeechSessionNonce, SpeechStatusKind } from './bindings.js';

export interface SpeechStatusEvent {
  status: SpeechStatusKind;
  nonce: SpeechSessionNonce | null;
  error?: string;
  finalizationReason?: 'recording_cap';
}

export interface SpeechVoiceLevelEvent {
  nonce: SpeechSessionNonce;
  level: number;
}

export type { SpeechStatusResponse } from './bindings.js';

export type SpeechHistoryOutcome =
  | 'copied'
  | 'clipboard-sta-unavailable'
  | 'clipboard-queue-full'
  | 'clipboard-invalid-text'
  | 'clipboard-timeout'
  | 'clipboard-publish-rejected';

export interface SpeechHistoryEntry {
  nonce: SpeechSessionNonce;
  transcript: string;
  outcome: SpeechHistoryOutcome;
}
