import { invoke } from '../ipc/invoke.js';
import { serialInvoke } from './ipcLane.js';
import type { Event, UnlistenFn } from '@tauri-apps/api/event';
import { listenHere } from '../ipc/subscriptions.js';
import {
  IPC_COMMANDS,
  type CopySpeechHistoryTranscriptRequest,
  type StartSpeechCaptureResponse,
  type StartSpeechCaptureRequest,
  type StopSpeechCaptureRequest
} from '../ipc/commands.js';
import {
  IPC_EVENTS,
  type SpeechStatusResponse,
  type SpeechVoiceLevelEvent
} from '../ipc/events.js';

export const SPEECH_VOICE_LEVEL_EVENT = IPC_EVENTS.speechVoiceLevel;
export const SPEECH_HISTORY_PANEL_OPEN_EVENT = IPC_EVENTS.speechHistoryPanelOpen;
export const SPEECH_HISTORY_PANEL_CLOSED_EVENT = IPC_EVENTS.speechHistoryPanelClosed;

export interface SpeechModelDownload {
  receivedBytes: number;
  totalBytes: number;
  file: string;
}

export interface SpeechModelStatus {
  state: 'missing' | 'unloaded' | 'loading' | 'downloading' | 'ready' | 'error';
  source: 'installed' | 'bundled' | null;
  error: string | null;
  /** Present while `state` is `downloading`. */
  download?: SpeechModelDownload | null;
}

export interface ImportSpeechModelResponse {
  cancelled: boolean;
  model: SpeechModelStatus;
}

/**
 * Total size of the pinned model files, for the download button label only. Keep in sync with
 * `MANIFEST` in `src-tauri/src/speech_model_download.rs` (652184014 + 8998286 + 9384 bytes).
 */
export const SPEECH_MODEL_DOWNLOAD_BYTES = 661_191_684;

export function downloadSpeechModel(): Promise<ImportSpeechModelResponse> {
  return invoke<ImportSpeechModelResponse>(IPC_COMMANDS.downloadSpeechModel);
}

export function cancelSpeechModelDownload(): Promise<void> {
  return invoke<void>(IPC_COMMANDS.cancelSpeechModelDownload);
}

export function importSpeechModel(): Promise<ImportSpeechModelResponse> {
  return invoke<ImportSpeechModelResponse>(IPC_COMMANDS.importSpeechModel);
}

export function importSpeechModelFolder(): Promise<ImportSpeechModelResponse> {
  return invoke<ImportSpeechModelResponse>(IPC_COMMANDS.importSpeechModelFolder);
}

export interface ShowSpeechHistoryPanelRequest {
  anchorLeft: number;
  anchorWidth: number;
}

export function startSpeechCapture(reservation: StartSpeechCaptureRequest): Promise<StartSpeechCaptureResponse> {
  const request = reservation;
  return serialInvoke('speech', () =>
    invoke<StartSpeechCaptureResponse>(IPC_COMMANDS.startSpeechCapture, { request })
  );
}

export function captureSpeechPasteTarget(capture = true): Promise<number> {
  return serialInvoke('speech', () =>
    invoke<number>(IPC_COMMANDS.captureSpeechPasteTarget, { capture })
  );
}

export function stopSpeechCapture(request: StopSpeechCaptureRequest): Promise<SpeechStatusResponse> {
  return serialInvoke('speech', () =>
    invoke<SpeechStatusResponse>(IPC_COMMANDS.stopSpeechCapture, { request })
  );
}

export function copySpeechHistoryTranscript(
  request: CopySpeechHistoryTranscriptRequest
): Promise<void> {
  return invoke(IPC_COMMANDS.copySpeechHistoryTranscript, { request });
}

export function showSpeechHistoryPanel(request: ShowSpeechHistoryPanelRequest): Promise<void> {
  return invoke(IPC_COMMANDS.showSpeechHistoryPanel, { request });
}

export function hideSpeechHistoryPanel(): Promise<void> {
  return invoke(IPC_COMMANDS.hideSpeechHistoryPanel);
}

export function listenSpeechVoiceLevel(
  handler: (event: SpeechVoiceLevelEvent) => void
): Promise<UnlistenFn> {
  return listenHere<SpeechVoiceLevelEvent>(SPEECH_VOICE_LEVEL_EVENT, (event: Event<SpeechVoiceLevelEvent>) => {
    handler(event.payload);
  });
}
