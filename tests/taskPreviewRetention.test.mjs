import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { control } from './support/svelteControls.mjs';

const previewSource = readFileSync(new URL('../src/components/TaskPreviewSurface.svelte', import.meta.url), 'utf8');
const previewCss = readFileSync(new URL('../src/components/TaskPreviewSurface.css', import.meta.url), 'utf8');
const previewWrapper = readFileSync(new URL('../src/lib/taskbarPreview.ts', import.meta.url), 'utf8');
const taskbarWindowsWrapper = readFileSync(new URL('../src/lib/taskbarWindows.ts', import.meta.url), 'utf8');
const ipcCommands = readFileSync(new URL('../src/ipc/commands.ts', import.meta.url), 'utf8');
const taskWindowsRs = readFileSync(new URL('../src-tauri/src/task_windows/mod.rs', import.meta.url), 'utf8');
const taskWindowActionsRs = readFileSync(new URL('../src-tauri/src/task_windows/actions.rs', import.meta.url), 'utf8');
const taskWindowHelperRs = readFileSync(new URL('../src-tauri/src/task_windows/helper.rs', import.meta.url), 'utf8');
const mainRs = readFileSync(new URL('../src-tauri/src/main.rs', import.meta.url), 'utf8');

function functionBody(source, name) {
  const start = source.indexOf(`function ${name}`);
  assert.notEqual(start, -1, `${name} exists`);
  const braceStart = source.indexOf('{', start);
  let depth = 0;
  for (let index = braceStart; index < source.length; index += 1) {
    const char = source[index];
    if (char === '{') depth += 1;
    if (char === '}') depth -= 1;
    if (depth === 0) return source.slice(braceStart + 1, index);
  }
  assert.fail(`${name} body closes`);
}

function cssRule(source, selector) {
  const escapedSelector = selector.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const match = source.match(new RegExp(`${escapedSelector}\\s*\\{([\\s\\S]*?)\\n\\}`));
  assert.ok(match, `${selector} rule exists`);
  return match[1];
}

test('preview outer root owns full-bounds hover retention handlers', () => {
  assert.match(previewSource, /function handlePreviewPointerEnter\(/);
  assert.match(previewSource, /function handlePreviewPointerLeave\(/);
  assert.doesNotMatch(previewSource, /onMouseEnter=\{\(\) => void emit\(TASK_PREVIEW_HOVER_ENTER_EVENT\)\}/);
  assert.doesNotMatch(previewSource, /hideTaskWindowPreview\(/);
  assert.match(previewSource, /emitPreviewHideRequest|TASK_PREVIEW_HIDE_REQUEST_EVENT/);
});

test('preview pointer leave ignores top-half/internal transitions and hides only outside root', () => {
  const leaveBody = functionBody(previewSource, 'handlePreviewPointerLeave');
  assert.match(leaveBody, /event\.currentTarget/);
  assert.match(leaveBody, /event\.relatedTarget/);
  assert.match(leaveBody, /contains\(relatedTarget\)/);
  assert.match(leaveBody, /return;/);
  assert.match(leaveBody, /await requestPreviewHide\('schedule'\)/);
});

test('scheduled hide keeps preview alive until backend hide event arrives', () => {
  const hideBody = functionBody(previewSource, 'requestPreviewHide');
  assert.match(hideBody, /if \(mode === 'immediate'\)/);
  assert.match(hideBody, /preview = null;/);
  assert.doesNotMatch(hideBody, /if \(mode === 'schedule'\)[\s\S]*preview = null;/);
});

test('close previewed task window wrapper validates external hwnd and command wiring', () => {
  assert.match(previewWrapper, /export function closePreviewedTaskWindow\(hwnd: string, galleryNonce\?: string \| null\): Promise<void>/);
  assert.match(previewWrapper, /if \(!hwnd\.trim\(\)\)/);
  assert.match(previewWrapper, /invoke\(IPC_COMMANDS\.closeTaskWindow, \{ hwnd \}\)/);
  assert.match(previewWrapper, /invoke\(IPC_COMMANDS\.closeTaskGalleryPreviewedWindow, \{ args: \{ nonce: galleryNonce, hwnd \} \}\)/);
  assert.match(ipcCommands, /closeTaskWindow: 'close_task_window'/);
  assert.match(taskbarWindowsWrapper, /closeTaskWindow\(hwnd: string\): Promise<void>/);
  assert.match(taskWindowsRs, /pub async fn close_task_window\(\s*window: tauri::WebviewWindow,\s*hwnd: String,?\s*\) -> Result<\(\), IpcError>/);
  assert.match(taskWindowsRs, /reject_internal_shell_hwnd|is_jasonshell_window/);
  assert.match(mainRs, /task_windows::close_task_window/);
});

test('task window close is request-only and never terminates or elevates', () => {
  assert.match(taskWindowActionsRs, /SendMessageTimeoutW/);
  assert.match(taskWindowActionsRs, /PostMessageW/);
  assert.match(taskWindowActionsRs, /revalidate_close_target/);
  assert.match(taskWindowActionsRs, /close_followup\(/);
  assert.doesNotMatch(taskWindowActionsRs.split('#[cfg(test)]')[0], /TerminateProcess|PROCESS_TERMINATE|spawn_task_window_helper|elevate_close_target/);
  assert.doesNotMatch(taskWindowHelperRs, /TerminateProcess|PROCESS_TERMINATE|--task-window-helper/);
  assert.doesNotMatch(mainRs, /handle_task_window_helper_args/);
  assert.match(mainRs, /match launchers::handle_launch_pinned_taskbar_helper_args\(\)/);
  assert.match(mainRs, /Err\(error\) => \{\r?\n\s*eprintln!/);
  assert.doesNotMatch(mainRs, /tauri::Builder::default\(\)[\s\S]*handle_launch_pinned_taskbar_helper_args/);
});
