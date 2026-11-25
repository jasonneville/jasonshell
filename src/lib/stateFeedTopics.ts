/**
 * Payload type of every state-feed topic, built from the generated bindings. A topic exists here only
 * once its Rust side ships (`src-tauri/src/state_feed/topics.rs`). `stateFeed<K extends StateTopic>`
 * indexes this interface with `K`, so a topic added to the Rust enum without a payload type here fails
 * to compile.
 */
import type {
  AudioState,
  PinnedStackFolder,
  PinnedTaskbarLauncher,
  StateTopic,
  SystemTrayIconSnapshot,
  TaskbarWindowsSnapshot,
  UiStateSnapshot,
  UpdaterStatus
} from '../ipc/bindings.js';
import type { SpeechHistoryEntry, SpeechStatusEvent } from '../ipc/events.js';
import type { QuickCommandRunHistoryEntry } from './quickCommands';
import type { ShellSettings } from './settings';
import type { SpeechModelStatus } from './speech';

export type { StateTopic };

/**
 * Three payloads use the renderer's own narrower declaration of the wire type (`ShellSettings`,
 * `QuickCommandRunHistoryEntry`, `SpeechHistoryEntry`, `SpeechModelStatus`): the same JSON, with literal
 * unions where Rust sends a string and a required `runId` Rust always fills.
 */
export interface StateTopicPayloads {
  settings: ShellSettings;
  'ui-state': UiStateSnapshot;
  'stack-pins': PinnedStackFolder[];
  'taskbar-windows': TaskbarWindowsSnapshot;
  'taskbar-launchers': PinnedTaskbarLauncher[];
  audio: AudioState;
  'tray-icons': SystemTrayIconSnapshot[];
  'quick-command-history': QuickCommandRunHistoryEntry[];
  /** The latest status transition (the wire shape of the retired `speech:status-changed` event). */
  'speech-status': SpeechStatusEvent;
  'speech-history': SpeechHistoryEntry[];
  /** The wire `ModelStatus` with its state narrowed to the values Rust produces. */
  'speech-model': SpeechModelStatus;
  updater: UpdaterStatus;
}
