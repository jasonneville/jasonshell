/**
 * Payload type of every state-feed topic, built from the generated bindings. A topic exists here only
 * once its Rust side ships (`src-tauri/src/state_feed/topics.rs`). `stateFeed<K extends StateTopic>`
 * indexes this interface with `K`, so a topic added to the Rust enum without a payload type here fails
 * to compile.
 */
import type {
  AudioPeakSnapshot,
  AudioState,
  IslandGlance,
  PinnedStackFolder,
  PinnedTaskbarLauncher,
  StateTopic,
  SystemStatus,
  SystemTrayIconSnapshot,
  TaskbarWindowsSnapshot,
  MediaSnapshot,
  UiStateSnapshot,
  UpdaterStatus,
  NotificationCenterSnapshot,
  VirtualDesktopSnapshot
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
  /** Battery, network, CPU, memory and system-drive readings for the top-bar widgets and the island panel. */
  'system-status': SystemStatus;
  /** The system now-playing media session, or `{ session: null }` (the top-bar island pill and its panel). */
  media: MediaSnapshot;
  /** The Windows virtual desktop list and the current desktop (top bar only). */
  'virtual-desktops': VirtualDesktopSnapshot;
  /** Notification center entries, unread count, Do Not Disturb and Focus Assist (top bar bell and the flyout only). */
  'notification-center': NotificationCenterSnapshot;
  /** Linear output peak level 0..1 (~30 Hz, quantised to 0.01) for the top-bar island pill waveform (top bar only). */
  'audio-peak': AudioPeakSnapshot;
  /** The island pill's page, units and weather glance (top bar and island panel only). */
  'island-glance': IslandGlance;
}
