import '../../../src/app.css';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import { mount, tick } from 'svelte';
import { surfaceComponentLoaders } from '../../../src/lib/surfaceLoader';
import { applyThemeToElement } from '../../../src/lib/themes';
import { createCustomTheme } from '../../../src/lib/themePalette';
import { context, processRow, snapshot } from '../../components/fixtures/system-info';
import type { AudioState } from '../../../src/lib/audio';
import { createFakeStateFeed } from '../../support/mockStateFeed';

const query = new URLSearchParams(location.search);
const surface = query.get('surface');
if (surface !== 'audio-panel' && surface !== 'tray-panel' && surface !== 'process-manager') throw new Error('Unsupported audit surface');
let audio: AudioState = {
  masterVolumePercent: 42, defaultOutputDeviceId: 'desk', defaultInputDeviceId: 'mic',
  outputDevices: [{ id: 'desk', name: 'Desk speakers' }, { id: 'usb', name: 'USB headset' }],
  inputDevices: [{ id: 'mic', name: 'Desk microphone' }],
  sessions: [{ id: 'editor', name: 'Fixture editor', processId: 101, volumePercent: 35 }]
};
const iconUrl = 'http://icon.localhost/00000000000000000000000000000000';
const icons = Array.from({ length: 12 }, (_, index) => ({ id: `icon-${index}`, commandId: index + 1, index, label: `Fixture notification ${index + 1}`, iconUrl, hasNativeIcon: true }));
// Rust owns both lists: the panels follow the `audio` and `tray-icons` feeds, and the mutation commands below only
// change that state and notify, the way the real commands do.
const trayRows = (revision: number) => icons.map((icon, index) => index === 11 ? { ...icon, label: `${icon.label} revision ${revision}` } : icon);
let trayRevision = 1;
const feed = createFakeStateFeed({ audio, 'tray-icons': trayRows(trayRevision) });
const setAudio = (next: AudioState) => { audio = next; feed.publish('audio', audio); return audio; };
const publishTray = () => feed.publish('tray-icons', trayRows(++trayRevision));
let releaseTrayRelay: (() => void) | undefined;
let delayTrayRelay = false;
const processes = [processRow(101, 'Fixture Editor'), processRow(102, 'Fixture Sync')];
let manager = context();
const calls: { command: string; args: unknown }[] = [];
const missing: string[] = [];
mockWindows(surface);
mockIPC((command, args) => {
  calls.push({ command, args });
  if (feed.handles(command)) return feed.invoke(command, args as Record<string, unknown>, surface);
  const data = args as { request?: { volumePercent: number; deviceId: string; id: string }; tab: string; openGeneration: number; tabRevision: number };
  switch (command) {
    case 'set_master_volume': return setAudio({ ...audio, masterVolumePercent: data.request!.volumePercent });
    case 'set_default_audio_output_device': return setAudio({ ...audio, defaultOutputDeviceId: data.request!.deviceId });
    case 'set_app_volume': return setAudio({ ...audio, sessions: audio.sessions.map(session => ({ ...session, volumePercent: data.request!.volumePercent })) });
    case 'invoke_system_tray_icon':
      if (data.request?.id === 'icon-1') throw new Error('Fixture relay rejected');
      if (delayTrayRelay) {
        delayTrayRelay = false;
        return new Promise<void>(resolve => { releaseTrayRelay = () => { publishTray(); resolve(); }; });
      }
      publishTray();
      return;
    case 'get_process_manager_context': return manager;
    case 'list_processes': return processes;
    case 'list_taskbar_process_windows': return [];
    case 'set_process_manager_tab': return manager = context(data.openGeneration, data.tabRevision, data.tab);
    case 'get_system_info_snapshot': return snapshot(manager.openGeneration, manager.tabRevision);
    case 'hide_tray_panel': case 'hide_audio_panel': case 'hide_process_manager': return;
    // Tray hover-pin relay on press/focus (feat(tray) b9542ba); the Rust side is not under test here.
    case 'relay_shell_event': return;
    default: missing.push(command); throw new Error(`Unmocked panel audit command: ${command}`);
  }
}, { shouldMockEvents: true });
const theme = query.get('theme');
const translucent = createCustomTheme('base-dark', 'Translucent renderer audit', 'custom:ui-audit-panels');
applyThemeToElement(theme === 'translucent' ? { ...translucent, palette: { ...translucent.palette,
  '--js-color-surface': '#10182699', '--js-color-surface-raised': '#26364bb3', '--js-color-surface-overlay': '#17253980'
} } : theme === 'light' ? 'base-light' : 'base-dark');
const { default: Component } = await surfaceComponentLoaders[surface]();
mount(Component, { target: document.getElementById('app')! });
await tick();
Object.assign(window, { audit: { calls, missing, emit, feed,
  delayNextTrayRelay: () => { delayTrayRelay = true; },
  releaseTrayRelay: () => {
    if (!releaseTrayRelay) throw new Error('No pending mocked tray relay');
    const release = releaseTrayRelay;
    releaseTrayRelay = undefined;
    release();
  }
} });
