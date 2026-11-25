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

export type { SpeechIntent, SpeechSessionNonce, SpeechStatusKind, VoiceFeedback } from './bindings.js';
import type { SpeechIntent, SpeechSessionNonce, SpeechStatusKind, VoiceFeedback } from './bindings.js';

export interface SpeechStatusEvent {
  status: SpeechStatusKind;
  nonce: SpeechSessionNonce | null;
  error?: string;
  finalizationReason?: 'recording_cap';
  /** Voice command feedback: a closed shape that carries at most a grammar label, never what was heard. */
  command?: VoiceFeedback;
}

/** The payload of `speech:toggle`: a start carries the reservation and what the capture is for. */
export type SpeechHotkeyActivation =
  | { kind: 'start'; reservationId: number; intent: SpeechIntent }
  | { kind: 'stop'; nonce: number };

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
