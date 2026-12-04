import test from 'node:test';
import { normalizeRust } from './support/repoSource.mjs';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

// Source-wiring contracts, NOT HWND execution or Windows focus-timing evidence.
const read = path => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8').replace(/\r\n/g, '\n');
const settings = read('src-tauri/src/settings_panel.rs');
const manager = read('src-tauri/src/process_manager.rs');
const main = read('src-tauri/src/main.rs');
const between = (source, start, end) => {
  const from = source.indexOf(start); const to = source.indexOf(end, from + start.length);
  assert.ok(from >= 0 && to > from, `Missing source boundary ${start} / ${end}`);
  return source.slice(from, to);
};

test('Settings toggle is opt-in, reads native visibility before show, and reuses capture-retiring hide', () => {
  assert.match(normalizeRust(settings), /#\[serde\(default\)\]\s+pub toggle: bool/);
  const show = between(settings, 'pub async fn show_settings_panel(', '#[tauri::command]\n#[specta::specta]\npub fn hide_settings_panel');
  // Lazy window: an absent panel is not open, so the toggle reads the registry's visibility, not a window.
  assert.match(normalizeRust(show), /if request\.toggle && crate::lazy_windows::is_open\(&app_handle, SETTINGS_PANEL_LABEL\)\s*\{\s*return hide_settings_panel_for\(&app_handle, Reason::ToggleOff\)/s);
  const ordinary = show.slice(show.indexOf('if request.toggle'));
  assert.ok(ordinary.indexOf('return hide_settings_panel_for') < ordinary.indexOf('.show()'));
  const hide = between(settings, 'pub fn hide_settings_panel(', 'pub(crate) fn install_capture_lifecycle');
  assert.ok(hide.indexOf('retire_settings_capture()') < hide.indexOf('request_hide('));
});

test('PM toggle authorizes origin, reads native visibility and hides before opening a new context', () => {
  assert.match(normalizeRust(manager), /#\[serde\(default\)\]\s+pub toggle: bool/);
  const dispatch = between(manager, 'pub async fn show_process_manager(', '/// Trusted native menu dispatcher');
  // Authorized first; origin is limited to the two bars and must be the registered instance of that label (no spoofed same-label window).
  assert.match(normalizeRust(dispatch), /crate::ipc::policy::authorize\(&window, "show_process_manager"\)\?; let caller = window\.label\(\)\.to_string\(\); if \(caller != BOTTOM_BAR_LABEL && caller != TOP_BAR_LABEL\) \|\| !same_registered_instance\(&window, &caller\)/);
  assert.match(normalizeRust(dispatch), /request\.toggle && request\.focus_pid\.is_none\(\)/);
  // Lazy window: an absent manager is not open, so the toggle reads the registry's visibility, not a window.
  assert.match(normalizeRust(dispatch), /if request\.toggle && request\.focus_pid\.is_none\(\) && crate::lazy_windows::is_open\(&app_handle, PROCESS_MANAGER_LABEL\)\s*\{\s*return \(?hide_process_manager_for\(&app_handle, Reason::ToggleOff\)/);
  assert.ok(dispatch.indexOf('hide_process_manager_for(&app_handle, Reason::ToggleOff)') < dispatch.indexOf('open_process_manager(app_handle, request, Some(intent), below_top_bar)'));
  const hide = between(manager, 'pub(crate) fn hide_process_manager_for(', 'pub async fn list_processes(');
  assert.ok(hide.indexOf('retire_system_info(app_handle)?') < hide.indexOf('request_hide('));
  assert.doesNotMatch(normalizeRust(hide), /open_generation|\.open\(|show_process_manager_native/);
});

test('the native task-menu PID route explicitly disables toggling', () => {
  const menu = read('src-tauri/src/taskbar_menu.rs');
  const requests = [...menu.matchAll(/ShowProcessManagerRequest\s*\{([^}]+)\}/g)];
  // The popup-menu route was removed with the native task-window menu.
  assert.equal(requests.length, 1);
  for (const [, request] of requests) {
    assert.match(request, /focus_pid: Some\(focus_pid\)/);
    assert.match(request, /toggle: false/);
  }
});

test('deferred panel blur binds concrete window and fences refocus/destroy with atomic revisions', () => {
  const lifecycle = between(main, '.on_window_event(|window, event| {', 'if window.label() == shell_windows::QUICK_LAUNCH_PANEL_LABEL');
  assert.match(lifecycle, /SETTINGS_PANEL_LABEL => Some\(&SETTINGS_BLUR_REVISION\)/);
  assert.match(lifecycle, /PROCESS_MANAGER_LABEL => Some\(&PROCESS_MANAGER_BLUR_REVISION\)/);
  assert.match(lifecycle, /WindowEvent::Focused\(_\) \| WindowEvent::Destroyed/);
  assert.match(lifecycle, /revision\.fetch_add\(1, std::sync::atomic::Ordering::SeqCst\)/);
  const delayed = lifecycle.slice(lifecycle.indexOf('if let (Some(revision), Some(expected))'));
  assert.match(delayed, /let panel = window\.clone\(\)/);
  assert.match(delayed, /Duration::from_millis\(150\)/);
  assert.ok(delayed.indexOf('run_on_main_thread(move ||') < delayed.indexOf('revision.load('));
  assert.match(delayed, /revision\.load\(std::sync::atomic::Ordering::SeqCst\) != expected\s*\|\| !panel\.is_visible\(\)\.unwrap_or\(false\)\s*\|\| panel\.is_focused\(\)\.unwrap_or\(false\)/);
  // The focus-loss dismissal itself (guards, then one request) is pinned by behaviour: surface_hide/glue_tests.rs and
  // lazy_windows/glue_tests.rs (is_dismissed), not by text.
  assert.doesNotMatch(delayed, /get_webview_window/);
});

test('PM work suspends immediately, while context retirement follows successful actual hide', () => {
  const delayed = between(main, 'if let (Some(revision), Some(expected))', 'if window.label() == shell_windows::QUICK_LAUNCH_PANEL_LABEL');
  assert.ok(delayed.indexOf('suspend_system_info(window.app_handle())') >= 0);
  assert.ok(delayed.indexOf('suspend_system_info(window.app_handle())') < delayed.indexOf('tauri::async_runtime::spawn('));
  // Retirement runs inside the dismissal request (on_dismissed, then again idempotently after the hide): the order is pinned by
  // behaviour in surface_hide/glue_tests.rs.
});
