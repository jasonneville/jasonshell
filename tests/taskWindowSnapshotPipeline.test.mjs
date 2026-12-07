import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { normalizeRust } from './support/repoSource.mjs';

const topBarSource = readFileSync(new URL('../src/components/TopBar.svelte', import.meta.url), 'utf8');
const bottomBarSource = readFileSync(new URL('../src/components/BottomBar.svelte', import.meta.url), 'utf8');
const taskbarWindowsSource = readFileSync(new URL('../src/lib/taskbarWindows.ts', import.meta.url), 'utf8');
const taskbarUiSource = readFileSync(new URL('../src/lib/taskbarUi.ts', import.meta.url), 'utf8');
const modSource = readFileSync(new URL('../src-tauri/src/task_windows/mod.rs', import.meta.url), 'utf8');
const windowsSource = readFileSync(new URL('../src-tauri/src/task_windows/windows.rs', import.meta.url), 'utf8');
const notificationsSource = readFileSync(new URL('../src-tauri/src/task_windows/notifications.rs', import.meta.url), 'utf8');
const contractsSource = readFileSync(new URL('../src-tauri/src/contracts.rs', import.meta.url), 'utf8');

test('task window snapshots are producer-driven, not permanent frontend polls', () => {
  assert.doesNotMatch(bottomBarSource, /setInterval\(\(\) => \{[\s\S]*refreshTaskbarWindows\(\)/);
  assert.doesNotMatch(taskbarWindowsSource, /listOpenTaskWindows/);
  assert.doesNotMatch(bottomBarSource + topBarSource, /taskbar:windows-snapshot|TASKBAR_WINDOWS_SNAPSHOT_EVENT/);
  assert.match(taskbarWindowsSource, /requestTaskbarWindowsRefresh/);
});

test('task window snapshot stream notifies the state feed with last snapshot fallback', () => {
  assert.match(modSource, /TaskbarWindowsSnapshot/);
  assert.doesNotMatch(modSource, /TASKBAR_WINDOWS_SNAPSHOT_EVENT/);
  assert.match(windowsSource, /TASKBAR_SNAPSHOT_SEQUENCE/);
  assert.match(windowsSource, /state_feed::notify\(app, crate::state_feed::StateTopic::TaskbarWindows\)/);
  assert.doesNotMatch(contractsSource, /LIST_OPEN_TASK_WINDOWS/);
});

test('notification lookup cache is bounded and negative-cached', () => {
  assert.match(notificationsSource, /negative|miss/i);
  assert.match(notificationsSource, /ttl|time to live|Duration::from_secs/i);
  assert.match(notificationsSource, /cache/i);
  assert.match(notificationsSource, /MAX_APP_INSTALL_PATH_CACHE_ENTRIES/);
  assert.match(notificationsSource, /VecDeque|evict|retain/);
});

test('producer avoids holding locks across enum/winrt/icon emit', () => {
  assert.match(windowsSource, /EnumWindows/);
  assert.match(windowsSource, /task_window_activity_state/);
  assert.doesNotMatch(windowsSource, /lock\(\)[\s\S]{0,300}(EnumWindows|window_icon_url|emit_to)/);
});

test('taskbar snapshot worker keeps watchdog cadence and prioritizes native refreshes', () => {
  assert.match(normalizeRust(windowsSource), /const TASKBAR_SNAPSHOT_REFRESH_CADENCE: Duration = Duration::from_secs\(1\);/);
  assert.match(normalizeRust(windowsSource), /const TASKBAR_REFRESH_NATIVE_COALESCE: Duration = Duration::from_millis\(NATIVE_COALESCE_MS\);/);
  assert.match(normalizeRust(windowsSource), /const TASKBAR_REFRESH_MANUAL_COALESCE: Duration = Duration::from_millis\(120\);/);
  assert.match(normalizeRust(windowsSource), /const TASKBAR_SNAPSHOT_MAX_AGE: Duration = Duration::from_millis\(1_120\);/);
  assert.doesNotMatch(normalizeRust(windowsSource), /refresh_taskbar_snapshot_now\(Some\(&app\)\);\s*loop \{/);
  assert.match(normalizeRust(windowsSource), /SNAPSHOT_WORKERS\.get_or_init\(Default::default\)\.spawn\(move \|\| \{/);
  assert.match(normalizeRust(windowsSource), /fn ensure_taskbar_snapshot_worker_started\([\s\S]*?if SNAPSHOTS_STOPPED\.load\(Ordering::Acquire\) \{ return; \}/);
  assert.match(normalizeRust(windowsSource), /fn stop_and_drain_snapshots\(\)[^{]*\{\s*SNAPSHOTS_STOPPED\.store\(true, Ordering::Release\);\s*(?:\/\/[^\n]*\s*)?request_taskbar_snapshot_refresh\(\);\s*SNAPSHOT_WORKERS\.get_or_init\(Default::default\)\.drain\(\)/);
  assert.match(normalizeRust(windowsSource), /mpsc::sync_channel::<TaskbarRefreshRequest>\(8\)/);
  assert.match(normalizeRust(windowsSource), /let mut last_refresh_at = Instant::now\(\);/);
  // RS-06: 1 s watchdog only while the TaskbarWindows feed has subscribers (15 s idle wait otherwise).
  assert.match(normalizeRust(windowsSource), /let subscribed = crate::state_feed::has_subscribers\(&app, crate::state_feed::StateTopic::TaskbarWindows\);\s*let next_refresh_at = last_refresh_at \+ taskbar_watchdog_cadence\(subscribed\);/);
  assert.match(normalizeRust(windowsSource), /rx\.recv_timeout\(next_refresh_at\.saturating_duration_since\(Instant::now\(\)\)\)/);
  assert.match(normalizeRust(windowsSource), /let mut due = request_due_at\(request\);/);
  assert.match(normalizeRust(windowsSource), /request = coalesce_request\(request, next\);/);
  assert.match(normalizeRust(windowsSource), /TaskbarRefreshReason::Native => TASKBAR_REFRESH_NATIVE_COALESCE/);
  assert.match(normalizeRust(windowsSource), /request_taskbar_snapshot_refresh_native/);
  assert.doesNotMatch(normalizeRust(windowsSource), /thread::sleep\(remaining\)/);
  assert.match(normalizeRust(windowsSource), /last_refresh_at = Instant::now\(\);/);
  assert.match(windowsSource, /refresh_taskbar_snapshot_now\(Some\(&app\)\)/);
  assert.match(modSource, /refresh_taskbar_snapshot_now\(Some\(app\)\)\.ok\(\);\s*windows::ensure_taskbar_snapshot_worker_started/);
  assert.doesNotMatch(windowsSource, /setInterval|setTimeout|frontend poll/i);
});
