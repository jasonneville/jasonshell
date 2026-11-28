import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { normalizeRust } from './support/repoSource.mjs';
import { extractFunction } from './support/sourceExtract.mjs';

const stackPopup = readFileSync('src-tauri/src/stack_popup.rs', 'utf8');
const stackClipboard = readFileSync('src-tauri/src/stack_popup/clipboard.rs', 'utf8');
const processManager = readFileSync('src-tauri/src/process_manager.rs', 'utf8');
const taskPreview = readFileSync('src-tauri/src/task_preview.rs', 'utf8');
const appbar = readFileSync('src-tauri/src/appbar.rs', 'utf8');

test('stack archive extraction and recursive file ops run behind blocking task boundaries', () => {
  const extractStackArchive = extractFunction(stackPopup, 'extract_stack_archive');
  assert.match(normalizeRust(extractStackArchive), /pub\s+async\s+fn\s+extract_stack_archive/);
  assert.match(normalizeRust(extractStackArchive), /tauri::async_runtime::spawn_blocking\(move \|\| run_archive_extraction_plan\(plan\)\)/);
  const runArchiveExtractionPlan = extractFunction(stackPopup, 'run_archive_extraction_plan');
  assert.match(normalizeRust(runArchiveExtractionPlan), /process_runner::run_process\(spec\)/);
  assert.doesNotMatch(normalizeRust(extractStackArchive), /\.status\(\)/, 'archive status wait must not remain on the async command path');

  const pasteStackItems = extractFunction(stackPopup, 'paste_stack_items');
  assert.match(normalizeRust(pasteStackItems), /pub\s+async\s+fn\s+paste_stack_items/);
  assert.match(normalizeRust(pasteStackItems), /clipboard::paste_stack_clipboard_items_async\(&app_handle, &state, destination, window, operation_id\)\.await/);

  const pasteAsync = extractFunction(stackClipboard, 'paste_stack_clipboard_items_async');
  const worker = pasteAsync.match(/tauri::async_runtime::spawn_blocking\(move \|\| \{([\s\S]*?)\n\s*\}\)\s*\.await/)?.[1] ?? '';
  assert.match(normalizeRust(worker), /paste_clipboard_items_progress\(\s*&clipboard,\s*&destination,\s*journal_dir\.as_deref\(\),\s*&worker_window,\s*&mut progress\b/);
  assert.ok(pasteAsync.indexOf('clipboard_for_paste(state)?') < pasteAsync.indexOf('spawn_blocking('), 'clipboard snapshot precedes worker');
  assert.ok(pasteAsync.indexOf('spawn_blocking(') < pasteAsync.indexOf('update_cut_clipboard_after_paste('), 'cut state updates after worker join');

  const deleteAsync = extractFunction(readFileSync('src-tauri/src/stack_popup/file_ops.rs', 'utf8'), 'delete_stack_item_path_async');
  assert.match(normalizeRust(deleteAsync), /spawn_blocking\(move \|\| delete_path\(&target\)\)/);
});

// Icon cache behaviour (hit while a miss extracts, TTLs, caps, single flight) is covered by the Rust
// tests in src-tauri/src/icon_store and process_manager::icon_cache_tests.

// Behavioural coverage lives in task_preview.rs `ordering_tests` (the guard is released
// before any window call and the request id is checked once on the UI thread).

test('appbar activation and cleanup native side effects happen outside runtime mutex guard', () => {
  const activate = extractFunction(appbar, 'activate_shell_surfaces');
  // RS-04: side effects, rollback and commit run on the `shell-activation` worker in
  // finish_activation; activate_shell_surfaces only plans, then hands off.
  assert.match(activate, /let\s+plan\s*=\s*\{[\s\S]*begin_activation_plan[\s\S]*shell-activation[\s\S]*finish_activation\(/);
  const finish = extractFunction(appbar, 'finish_activation');
  assert.match(finish, /run_activation_side_effects\([\s\S]*commit_activation_plan/);
  for (const body of [activate, finish]) {
    assert.doesNotMatch(body, /let\s+mut\s+state\s*=\s*state\.lock\(\)[\s\S]*(\.(show|hide)\(\)|register_appbar\(|reserve_appbar\()/);
  }

  const cleanup = extractFunction(appbar, 'cleanup_shell_surfaces');
  assert.match(cleanup, /let\s+mut\s+side_effects\s*=\s+begin_cleanup_plan/);
  assert.match(cleanup, /run_cleanup_side_effects/);
  assert.doesNotMatch(cleanup, /let\s+mut\s+state\s*=\s*state\.lock\(\)[\s\S]*unregister_appbar\(/);
  assert.doesNotMatch(cleanup, /let\s+mut\s+state\s*=\s*state\.lock\(\)[\s\S]*restore_taskbar\(/);
});

test('appbar cleanup signals both guards without joining before restoration', () => {
  const beginCleanup = extractFunction(appbar, 'begin_cleanup_plan');
  const takeHandles = extractFunction(appbar, 'take_runtime_guard_handles');
  const stopHandles = extractFunction(appbar, 'stop_runtime_guard_handles');

  assert.match(beginCleanup, /take_runtime_guard_handles\(&mut state\)/);
  assert.match(beginCleanup, /handles\.fullscreen_stop[\s\S]*?stop\.store\(true, Ordering::Release\)/);
  assert.match(beginCleanup, /handles\.taskbar_stop[\s\S]*?stop\.store\(true, Ordering::Release\)/);
  assert.doesNotMatch(beginCleanup, /stop_runtime_guard_handles\(|\.join\(\)/);
  assert.doesNotMatch(beginCleanup, /stop_fullscreen_guard\(/);
  assert.doesNotMatch(beginCleanup, /stop_taskbar_guard\(/);
  assert.doesNotMatch(takeHandles, /\.store\(true, Ordering::Relaxed\)/);
  assert.doesNotMatch(takeHandles, /\.join\(\)/);
  assert.match(stopHandles, /\.store\(true, Ordering::Relaxed\)/);
  assert.match(stopHandles, /\.join\(\)/);
});

test('process manager scheduler parks on the Wake condvar instead of a fixed 50 ms sleep tick (RS-05)', () => {
  // Wake semantics (no lost notification, timeout) are covered by process_manager::speed_tests.
  assert.doesNotMatch(readFileSync('src-tauri/src/process_manager/native_runtime.rs', 'utf8'), /sleep\(\s*(std::time::)?Duration::from_millis\(50\)\s*\)/);
});
