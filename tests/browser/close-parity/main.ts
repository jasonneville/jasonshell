import '../../../src/app.css';
import { mockIPC } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import { mount } from 'svelte';
import Calendar from '../../../src/components/CalendarPanelSurface.svelte';
import Audio from '../../../src/components/AudioPanelSurface.svelte';
import Tray from '../../../src/components/TrayPanelSurface.svelte';
import Speech from '../../../src/components/SpeechHistoryPanelSurface.svelte';
import Terminal from '../../../src/components/TerminalPanelSurface.svelte';
import { encodeTerminalFrame } from '../../../src/features/terminal/terminalFrames';
import { applyThemeToElement } from '../../../src/lib/themes';
import { createCustomTheme } from '../../../src/lib/themePalette';
import { createFakeStateFeed } from '../../support/mockStateFeed';

const panels = { calendar: Calendar, audio: Audio, tray: Tray, speech: Speech };
const query = new URLSearchParams(location.search);
const panel = query.get('panel') ?? 'calendar';
const ledger: string[] = [];
const relays: string[] = [];
const session = { sessionId: 'close-fixture', cwd: 'C:\\fixture', profile: 'powershell', title: 'PowerShell', running: true };
// The audio, tray and speech-history panels follow state-feed topics; this fixture serves them as the panel under test.
const windowLabel = panel === 'speech' ? 'speech-history-panel' : `${panel}-panel`;
const feed = createFakeStateFeed({
  audio: { masterVolumePercent: 42, inputDevices: [], outputDevices: [], sessions: [] },
  'tray-icons': [],
  'speech-history': []
});
mockIPC((command, payload) => {
  // The tray panel pins its hover preview through a Rust relay on press/focus (feat(tray) b9542ba). It is not the close
  // action under test, so it is recorded in its own ledger (the spec pins it) rather than the close-IPC ledger.
  if (command === 'relay_shell_event') {
    const { event } = payload as { event: { event: string; payload?: { state?: string } } };
    relays.push(`${event.event}:${event.payload?.state ?? ''}`);
    return;
  }
  ledger.push(command);
  if (feed.handles(command)) return feed.invoke(command, payload as Record<string, unknown>, windowLabel);
  switch (command) {
    case 'hide_audio_panel': case 'hide_calendar_panel': case 'hide_tray_panel': case 'hide_speech_history_panel': return;
    case 'list_stack_terminals': return [];
    case 'start_persistent_terminal': case 'start_stack_terminal': return session;
    case 'attach_stack_terminal_session': {
      // The backend replays its ring through the Channel the pane created (one raw OUTPUT frame).
      const channel = (payload as { channel: { onmessage: (message: unknown) => void } }).channel;
      const bytes = encodeTerminalFrame({ kind: 'output', offset: 0, bytes: new TextEncoder().encode('find me\r\n') });
      queueMicrotask(() => channel.onmessage(bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength)));
      return;
    }
    case 'ack_stack_terminal_output': case 'detach_stack_terminal_session': return;
    case 'resize_stack_terminal': return;
    default: throw new Error(`Unexpected mock IPC: ${command}`);
  }
}, { shouldMockEvents: true });

const theme = query.get('theme');
const custom = createCustomTheme('base-dark', 'Close parity translucent', 'custom:close-parity');
applyThemeToElement(theme === 'translucent' ? {
  ...custom, palette: { ...custom.palette, '--js-color-surface-overlay': '#10182699', '--js-color-surface-raised': '#26364bb3' }
} : theme === 'light' ? 'base-light' : 'base-dark');
const target = document.getElementById('app')!;
if (panel === 'terminal') {
  mount(Terminal, { target });
  Object.assign(window, { openFixtureTerminal: () => emit('terminal-panel:open') });
} else {
  if (!Object.hasOwn(panels, panel)) throw new Error(`Unknown fixture panel: ${panel}`);
  mount(panels[panel as keyof typeof panels], { target });
}
Object.assign(window, { closeParityLedger: ledger, closeParityRelays: relays });
