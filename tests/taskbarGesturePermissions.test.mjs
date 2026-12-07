import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

// Every IPC command a bottom-bar tile gesture calls must be granted to the `bottom-bar` window in the command inventory.
// A gesture wired to a command the window is denied (middle-click close used the preview-only close_task_window) passes
// every mocked test and fails only at runtime. Structured (JSON) check, not source text.
const inventory = JSON.parse(readFileSync(new URL('../src-tauri/ipc/commands.json', import.meta.url), 'utf8'));
const byName = new Map(inventory.map((command) => [command.name, command]));

const BOTTOM_BAR_GESTURE_COMMANDS = {
  'click / Enter on a tile': ['activate_task_window', 'request_taskbar_windows_refresh'],
  'middle-click close and context-menu Close': ['run_task_window_action'],
  'middle-click capsule / shift-click new instance': ['launch_task_window_instance'],
  'hover preview': ['show_task_window_preview', 'hide_task_window_preview'],
  'capsule gallery': ['show_task_gallery', 'hide_task_gallery'],
  'context menu overlay': ['show_context_menu_overlay']
};

for (const [gesture, commands] of Object.entries(BOTTOM_BAR_GESTURE_COMMANDS)) {
  test(`bottom-bar may call every command behind: ${gesture}`, () => {
    for (const name of commands) {
      const entry = byName.get(name);
      assert.ok(entry, `${name} is missing from src-tauri/ipc/commands.json`);
      assert.ok(entry.windows.includes('bottom-bar'), `${name} must list "bottom-bar" in its windows (has ${JSON.stringify(entry.windows)})`);
    }
  });
}
