import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { control, markupNodes } from './support/svelteControls.mjs';

const iconRegistry = readFileSync(new URL('../src/components/icons/materialSymbolIcons.ts', import.meta.url), 'utf8');
const stackPopup = readFileSync(new URL('../src/components/StackPopupSurface.svelte', import.meta.url), 'utf8');
const taskPreview = readFileSync(new URL('../src/components/TaskPreviewSurface.svelte', import.meta.url), 'utf8');
const processManager = readFileSync(new URL('../src/components/ProcessManagerSurface.svelte', import.meta.url), 'utf8');
const commandPanel = readFileSync(new URL('../src/components/CommandPanelSurface.svelte', import.meta.url), 'utf8');
const settingsPanel = readFileSync(new URL('../src/components/SettingsPanelSurface.svelte', import.meta.url), 'utf8');
const trayPanel = readFileSync(new URL('../src/components/TrayPanelSurface.svelte', import.meta.url), 'utf8');
const calendarPanel = readFileSync(new URL('../src/components/CalendarPanelSurface.svelte', import.meta.url), 'utf8');
// The Close button lives in the panel header component (src/features/git).
const stackGitPanel = readFileSync(new URL('../src/features/git/GitPanelHeader.svelte', import.meta.url), 'utf8');
const terminalPanel = readFileSync(new URL('../src/components/TerminalPanelSurface.svelte', import.meta.url), 'utf8');
const searchPanel = readFileSync(new URL('../src/components/SearchPanelSurface.svelte', import.meta.url), 'utf8');
const topBar = readFileSync(new URL('../src/components/TopBar.svelte', import.meta.url), 'utf8');
