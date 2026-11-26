import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';

const source = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
const ui = source('../src/components/StackPopupSurface.svelte');
const wrapper = source('../src/lib/stackPopup.ts');
const events = source('../src/ipc/events.ts');
const contracts = source('../src-tauri/src/contracts.rs');
const commands = source('../src-tauri/src/stack_popup.rs');
const clipboard = source('../src-tauri/src/stack_popup/clipboard.rs');
const fileOps = source('../src-tauri/src/stack_popup/file_ops.rs');
const models = source('../src-tauri/src/stack_popup/models.rs');
const auth = source('../src-tauri/src/stack_popup/auth.rs');

function handler(name) {
  const start = commands.indexOf(`fn ${name}(`);
  assert.ok(start >= 0, `${name} command exists`);
  const end = commands.indexOf('\n#[tauri::command]', start + 1);
  return commands.slice(start, end < 0 ? undefined : end);
}

test('one shared typed Stack file-operation event connects native emitter to popup-local listener', () => {
  assert.match(events, /stackFileOperationProgress:\s*'stack-operation:progress'/);
  assert.match(contracts, /stack-operation:progress/);
  assert.match(models + events, /operation_id|operationId/);
  assert.match(ui, /stackFileOperationProgress/);
  assert.doesNotMatch(ui, /\blisten\s*\(\s*IPC_EVENTS\.stackFileOperationProgress/,
    'do not use global listen for private operation events');
});

test('popup creates operation IDs, passes them to each slow mutation, and discards prior operation updates', () => {
  assert.match(ui, /operationId/);
  assert.match(wrapper, /operationId/);
  for (const name of ['paste_stack_items', 'delete_stack_items', 'extract_stack_archive']) {
    assert.match(handler(name), /operation_id:\s*String/);
    assert.match(handler(name), /policy::authorize\(&window/);
  }
  assert.match(ui, /(?:payload|progress)\.operationId\s*!==\s*\w+|\w+\s*!==\s*(?:payload|progress)\.operationId/,
    'late event for previous operation must not overwrite current status');
});

test('progress is emitted only to authorized originating window, not application-wide or other callers', () => {
  for (const name of ['paste_stack_items', 'delete_stack_items', 'extract_stack_archive']) {
    const body = handler(name);
    assert.match(body, /policy::authorize\(&window/);
    assert.match(body, /window:\s*WebviewWindow/);
    assert.doesNotMatch(body, /app_handle\.emit\s*\(/);
  }
  assert.match(commands + clipboard + fileOps, /emit_to\s*\(|window\.emit\s*\(|ipc::emit::to_label\(\s*&window,\s*window\.label\(\)/);
  assert.doesNotMatch(auth, /PASTE_STACK_ITEMS[^\n]*TOP_BAR|DELETE_STACK_ITEM[^\n]*TOP_BAR|EXTRACT_STACK_ARCHIVE[^\n]*TOP_BAR/);
});

test('paste reports planning, copy/move, refresh and completion or failure without guessing totals', () => {
  const implementation = commands + clipboard + fileOps + models;
  for (const stage of ['planning', 'copy', 'move', 'complete', 'fail']) {
    assert.match(implementation.toLowerCase(), new RegExp(stage), `${stage} lifecycle missing`);
  }
  assert.match(implementation, /(?:total_files|totalFiles)/);
  assert.match(implementation, /(?:completed_files|completedFiles)/);
  assert.match(implementation, /(?:total_bytes|totalBytes)/);
  assert.match(implementation, /(?:completed_bytes|completedBytes)/);
  assert.match(implementation, /(?:current_path|currentPath)/);
  assert.match(implementation, /(?:pre.scan|scan.*before|scan.*total)/i);
  assert.match(implementation, /(?:rename|fallback)/i);
  assert.match(ui, /(?:completedFiles|completed_files|totalFiles|total_files)/);
});

test('batch delete stages recoverable items; the permanent-delete test helper is the only delete_path and no Recycle Bin shell delete remains (WIN-35)', () => {
  assert.match(fileOps, /delete_path\s*\(/);
  assert.doesNotMatch(fileOps, /SHFileOperationW|FOF_ALLOWUNDO|FOF_NOCONFIRMATION|FOFX_RECYCLEONDELETE|fn recycle_path/);
  assert.match(handler('delete_stack_items'), /stage_deleted_items/);
  assert.doesNotMatch(handler('delete_stack_items'), /delete_stack_item_path_async|delete_path\(/);
  assert.match(ui, /deleteConfirmation/);
  assert.match(ui, /(?:completedItems|completed_items|completedPaths|completed_paths|deletedCount)/);
  assert.match(ui, /(?:totalItems|total_items|totalPaths|total_paths|paths\.length)/);
  assert.match(ui, /(?:indeterminate|folder)/i);
});

test('extract reports archive lifecycle and elapsed time, not invented percentages or file totals', () => {
  const extraction = handler('extract_stack_archive');
  assert.match(extraction + models + ui, /(?:archive_path|archivePath|archive\.path)/);
  assert.match(extraction + models + ui, /(?:elapsed_ms|elapsedMs|elapsed)/);
  assert.match(ui, /(?:indeterminate|extracting)/i);
  assert.doesNotMatch(extraction, /(?:percent|total_files|total_bytes)/i);
});

test('native completion waits for frontend listing before reporting finished', () => {
  assert.doesNotMatch(commands + clipboard, /progress\.phase\(\s*"refreshing"\s*\)/,
    'native commands must not report a frontend-only listing phase');
});
