import '../../../src/app.css';
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks';
import { emit } from '@tauri-apps/api/event';
import { mount, tick } from 'svelte';
import { defaultShellSettings } from '../../../src/lib/settings';
import { applyShellPreferences, defaultShellPreferences } from '../../../src/lib/shellPreferences';
import { surfaceComponentLoaders } from '../../../src/lib/surfaceLoader';
import { applyThemeToElement, SHELL_THEMES } from '../../../src/lib/themes';
import { context, snapshot } from '../../components/fixtures/system-info';
import { createFakeStateFeed } from '../../support/mockStateFeed';
import Gallery from './Gallery.svelte';

// Dev-only page. ?theme=<id> &density=compact &font=<id>; ?surface=<label> mounts a
// production surface over permissive mocked IPC instead of the kit gallery.
const query = new URLSearchParams(location.search);
applyThemeToElement(SHELL_THEMES.find(({ id }) => id === query.get('theme'))?.id ?? 'base-dark');
applyShellPreferences(
  { ...defaultShellPreferences, compactDensity: query.get('density') === 'compact', fontId: query.get('font') ?? defaultShellPreferences.fontId },
  { }
);

const icon = 'http://icon.localhost/00000000000000000000000000000000';
const command = (id: string, label: string) => ({
  id, label, mode: 'direct', targetPath: 'C:/fixture/mock.exe', args: ['--check'], commands: [], cwd: null, artifactLocation: 'C:\\fixture\\out', createdAtEpochMs: 1, updatedAtEpochMs: 1
});
const pinned = ['Explorer', 'Visual Studio Code', 'Terminal'].map((name) => ({
  name, shortcutPath: `C:\\fixture\\${name}.lnk`, targetPath: `C:\\fixture\\${name}.exe`, iconUrl: icon, arguments: null, workingDirectory: null
}));
const tasks = ['Inbox - Mail', 'app.css - jasonshell - Visual Studio Code', 'Terminal'].map((title, index) => ({
  hwnd: String(100 + index), title, processName: `fixture${index}.exe`, processId: 40 + index, processPath: `C:\\fixture${index}.exe`, iconUrl: icon,
  isActive: index === 1, isMinimized: index === 2, isBusy: index === 0, activityState: 'idle', attentionState: 'idle', toastCount: 0
}));
const processes = ['chrome.exe', 'node.exe', 'a-process-with-a-long-name.exe', 'svchost.exe'].map((name, index) => ({
  pid: 1200 + index, parentPid: 4, name, executablePath: `C:\\fixture\\${name}`, commandLine: name, cpuPercent: 3.4 * index, memoryBytes: 120_000_000 * (index + 1),
  memoryPercent: 4.2 * (index + 1), gpuPercent: index, startTimeMs: Date.UTC(2026, 10, 23, 8, index), threadCount: 24 + index, status: 'running', isKillable: index !== 3,
  listeningPorts: index === 1 ? [5173] : [], workspaceHint: index === 1 ? { label: 'jasonshell', rootPath: 'C:\\dev' } : null, iconUrl: icon, taskbarWindows: []
}));
let manager = context();
const fileNames = ['Documents', 'Pictures', 'report-final.docx', 'notes.md', 'A very long file name that has to truncate inside the details view.txt', ...Array.from({ length: 40 }, (_, index) => `file-${index + 1}.txt`)];
const folder = (path: string) => ({
  path, offset: 0, limit: fileNames.length, total: fileNames.length, hasMore: false, warnings: [],
  items: fileNames.map((name, index) => ({ path: `${path}\${name}`, name, kind: index < 2 ? 'folder' : 'file', typeLabel: index < 2 ? 'Folder' : 'Text document', sizeBytes: index < 2 ? null : 4096 * index, modifiedAt: Date.UTC(2026, 10, 20, 9, index), iconUrl: icon }))
});
const calls: string[] = [];

// Rust owns these lists: the surfaces follow state-feed topics instead of pulling them.
const feed = createFakeStateFeed({
  audio: {
    masterVolumePercent: 42, defaultOutputDeviceId: 'desk', defaultInputDeviceId: 'mic',
    outputDevices: [{ id: 'desk', name: 'Desk speakers' }, { id: 'usb', name: 'USB headset' }], inputDevices: [{ id: 'mic', name: 'Desk microphone' }],
    sessions: [{ id: 'editor', name: 'Fixture editor', processId: 1, volumePercent: 35 }, { id: 'music', name: 'Music player with a long name', processId: 2, volumePercent: 80 }]
  },
  'tray-icons': Array.from({ length: 9 }, (_, index) => ({ id: `t${index}`, commandId: index, index, label: `Tray icon ${index + 1}`, iconUrl: icon, hasNativeIcon: true })),
  'taskbar-windows': { windows: tasks },
  'taskbar-launchers': pinned,
  'stack-pins': [{ id: 'docs', name: 'Documents', path: 'C:\\Users\\fixture\\Documents' }, { id: 'dev', name: 'Projects', path: 'C:\\dev' }],
  settings: defaultShellSettings(),
  'quick-command-history': [],
  'speech-model': { state: 'missing', source: null, error: null },
  updater: { state: 'idle', currentVersion: '0.1.0' },
  'speech-status': { status: 'idle', nonce: 1 },
  'speech-history': [{ nonce: 1, transcript: 'Fixture transcript that is long enough to wrap onto a second line in this panel.', outcome: 'copied' }]
});

function respond(name: string, args: Record<string, unknown>): unknown {
  if (feed.handles(name)) return feed.invoke(name, args, new URLSearchParams(location.search).get('surface') ?? 'ui-kit');
  switch (name) {
    case 'load_shell_settings':
      return { ...defaultShellSettings(), quickCommands: { orderVersion: 1, listWidth: 200, history: [], entries: [command('a', 'Build release'), command('b', 'Run component tests')] } };
    case 'list_processes': return processes;
    case 'get_process_manager_context': return manager;
    case 'set_process_manager_tab': return manager = context(1, manager.tabRevision + 1, 'system_info');
    case 'get_system_info_snapshot': return snapshot(1, manager.tabRevision);
    case 'list_taskbar_process_windows': case 'list_workspaces': case 'list_stack_terminals': return [];
    case 'get_search_panel_payload': return {
      query: 'fix', statusMessage: '3 results', presentation: 'centered', selectedIndex: 0,
      results: [
        { id: 'app', kind: 'app', providerId: 'apps', title: 'Fixture application', subtitle: 'Desktop app' },
        { id: 'folder', kind: 'folder', providerId: 'local', title: 'Fixture folder', subtitle: 'C:\\Users\\fixture\\a\\rather\\long\\path\\to\\truncate', path: 'C:\\fixture' },
        { id: 'cmd', kind: 'command', providerId: 'commands', title: 'Run fixture build', subtitle: 'Quick Command' }
      ]
    };
    case 'get_stack_popup_request': return { path: 'C:\Users\fixture', requestId: 'ui-kit' };
    case 'read_stack_folder': return folder(String(args.path));
    case 'get_quick_command_notification': return { id: 'banner', label: 'Build release', status: query.get('status') ?? 'success' };
    default: return undefined;
  }
}

const surface = query.get('surface') as keyof typeof surfaceComponentLoaders | null;
mockWindows(surface ?? 'ui-kit');
mockIPC((name, args) => { calls.push(name); return respond(name, (args ?? {}) as Record<string, unknown>); }, { shouldMockEvents: true });
const target = document.getElementById('app')!;
if (surface) {
  const { default: Component } = await surfaceComponentLoaders[surface]();
  mount(Component, { target });
} else {
  mount(Gallery, { target });
}
await tick();
Object.assign(window, { uiKit: { calls, emit, pinned, themes: SHELL_THEMES.map(({ id }) => id) } });
