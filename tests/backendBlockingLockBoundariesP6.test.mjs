import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { normalizeRust } from './support/repoSource.mjs';

const stackPopupSource = readFileSync(new URL('../src-tauri/src/stack_popup.rs', import.meta.url), 'utf8');
const stackFileOpsSource = readFileSync(new URL('../src-tauri/src/stack_popup/file_ops.rs', import.meta.url), 'utf8');
const stackClipboardSource = readFileSync(new URL('../src-tauri/src/stack_popup/clipboard.rs', import.meta.url), 'utf8');

test('P6 phase 1 Stack archive extraction runs process status behind spawn_blocking', () => {
  assert.match(stackPopupSource, /pub\s+async\s+fn\s+extract_stack_archive\(/);
  assert.match(stackPopupSource, /tauri::async_runtime::spawn_blocking\(move \|\| run_archive_extraction_plan\(plan\)\)/);

  const commandBody = stackPopupSource.slice(
    stackPopupSource.indexOf('pub async fn extract_stack_archive'),
    stackPopupSource.indexOf('fn run_archive_extraction_plan')
  );
  assert.doesNotMatch(commandBody, /\.status\(\)/);

  const runnerBody = stackPopupSource.slice(
    stackPopupSource.indexOf('fn run_archive_extraction_plan'),
    stackPopupSource.indexOf('pub async fn show_stack_item_properties')
  );
  assert.match(runnerBody, /process_runner::ProcessRunSpec/);
  assert.match(runnerBody, /process_runner::run_process\(spec\)/);
  assert.match(runnerBody, /output\.status\.success\(\)/);
  assert.match(runnerBody, /Archive extraction failed with status \{\}/);
  assert.doesNotMatch(runnerBody, /Command::new/);
  assert.match(runnerBody, /Failed to extract archive: \{error\}/);
});

test('P6 phase 1 archive spawn_blocking remains while Phase 1 safety owns timeout/resource hardening', () => {
  const commandBody = stackPopupSource.slice(
    stackPopupSource.indexOf('pub async fn extract_stack_archive'),
    stackPopupSource.indexOf('fn run_archive_extraction_plan')
  );
  const runnerBody = stackPopupSource.slice(
    stackPopupSource.indexOf('fn run_archive_extraction_plan'),
    stackPopupSource.indexOf('pub async fn show_stack_item_properties')
  );

  assert.match(commandBody, /spawn_blocking\(move \|\| run_archive_extraction_plan\(plan\)\)/);
  assert.match(runnerBody, /process_runner::ProcessRunSpec/);
  assert.match(runnerBody, /process_runner::run_process\(spec\)/);
  assert.doesNotMatch(runnerBody, /Command::new/);
  assert.match(runnerBody, /timeout/);
});

test('P6 phase 1 Stack recursive paste and delete commands use async blocking boundaries', () => {
  assert.match(normalizeRust(stackPopupSource), /pub\s+async\s+fn\s+paste_stack_items\(/);
  const pasteCommand = stackPopupSource.slice(
    stackPopupSource.indexOf('pub async fn paste_stack_items('),
    stackPopupSource.indexOf('pub async fn delete_stack_items(')
  );
  assert.match(normalizeRust(pasteCommand), /clipboard::paste_stack_clipboard_items_async\(&app_handle,\s*&state,\s*destination,\s*window,\s*operation_id\)\.await/);
  assert.match(normalizeRust(stackClipboardSource), /pub\(crate\)\s+async\s+fn\s+paste_stack_clipboard_items_async/);
  const pasteBody = stackClipboardSource.slice(
    stackClipboardSource.indexOf('pub(crate) async fn paste_stack_clipboard_items_async'),
    stackClipboardSource.indexOf('fn update_cut_clipboard_after_paste')
  );
  assert.match(normalizeRust(pasteBody), /recovery_journal_dir\(app_handle\)\?/);
  assert.match(normalizeRust(pasteBody), /journal_dir\.as_deref\(\)/);
  const worker = pasteBody.match(/tauri::async_runtime::spawn_blocking\(move \|\| \{([\s\S]*?)\n\s*\}\)\s*\.await/)?.[1] ?? '';
  assert.match(normalizeRust(pasteBody), /let snapshot = clipboard_for_paste\(state\)\?/);
  assert.ok(pasteBody.indexOf('clipboard_for_paste(state)?') < pasteBody.indexOf('spawn_blocking('));
  assert.match(normalizeRust(pasteBody), /\}\)\s*\.await\s*\.map_err\([\s\S]*?\?;[\s\S]*?if matches!\(mode, ClipboardMode::Cut\) \{\s*update_cut_clipboard_after_paste\(state, clipboard_revision, worker_result\.retry_cut_paths\)/);
  const clipboardSnapshot = stackClipboardSource.slice(
    stackClipboardSource.indexOf('fn clipboard_for_paste('),
    stackClipboardSource.indexOf('pub(crate) fn paste_clipboard_items(')
  );
  assert.match(normalizeRust(clipboardSnapshot), /\.lock_or_recover\(\)[\s\S]*?\.clipboard\s*\.clone\(\)/);
  assert.match(normalizeRust(clipboardSnapshot), /read_native_file_clipboard\(\)\?/);

  assert.match(normalizeRust(stackFileOpsSource), /pub\(crate\)\s+async\s+fn\s+delete_stack_item_path_async/);
  assert.match(normalizeRust(stackFileOpsSource), /tauri::async_runtime::spawn_blocking\(move \|\| delete_path\(&target\)\)/);
});

test('P6 phase 1 keeps cheap stack commands off the new blocking job boundary', () => {
  // IPC-02: directory enumeration can hang on network/cloud paths, so these are async and
  // run their blocking body through run_blocking (never on the UI thread).
  assert.match(stackPopupSource, /pub\s+async\s+fn\s+read_stack_folder\(/);
  assert.match(stackPopupSource, /pub\s+async\s+fn\s+suggest_stack_paths\(/);
  assert.match(stackPopupSource, /run_blocking\("read_stack_folder"/);
  assert.match(stackPopupSource, /run_blocking\("suggest_stack_paths"/);
});

test('P6 phase 1 clipboard source has RAII guards and drop-effect ordering', () => {
  assert.match(stackClipboardSource, /struct ClipboardSession;/);
  assert.match(stackClipboardSource, /struct GlobalLockGuard \{/);
  assert.match(stackClipboardSource, /struct OwnedGlobalMem \{/);
  assert.match(stackClipboardSource, /impl Drop for ClipboardSession/);
  assert.match(stackClipboardSource, /impl Drop for GlobalLockGuard/);
  assert.match(stackClipboardSource, /impl Drop for OwnedGlobalMem/);
  assert.match(stackClipboardSource, /SetClipboardData\(effect_format, Some\(HANDLE\(effect_handle\.0\)\)\)/);
  assert.match(stackClipboardSource, /SetClipboardData\(CF_HDROP\.0 as u32, Some\(HANDLE\(hdrop\.0\)\)\)/);
  assert.match(stackClipboardSource, /match SetClipboardData\(CF_HDROP\.0 as u32, Some\(HANDLE\(hdrop\.0\)\)\)/);
  assert.match(stackClipboardSource, /Failed to empty clipboard after file clipboard publish failure/);
});
