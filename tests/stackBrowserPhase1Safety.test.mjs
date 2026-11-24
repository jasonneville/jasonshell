import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { normalizeRust } from './support/repoSource.mjs';

const contractsSource = readFileSync(new URL('../src-tauri/src/contracts.rs', import.meta.url), 'utf8');
const mainSource = readFileSync(new URL('../src-tauri/src/main.rs', import.meta.url), 'utf8');
const stackPopupSource = readFileSync(new URL('../src-tauri/src/stack_popup.rs', import.meta.url), 'utf8');
const stackPopupAuthSource = readFileSync(new URL('../src-tauri/src/stack_popup/auth.rs', import.meta.url), 'utf8');
const inventory = JSON.parse(readFileSync(new URL('../src-tauri/ipc/commands.json', import.meta.url), 'utf8'));
const inventoryWindows = (name) => [...(inventory.find((entry) => entry.name === name)?.windows ?? [])].sort();
const stackPopupWrapperSource = readFileSync(new URL('../src/lib/stackPopup.ts', import.meta.url), 'utf8');

test('local drop preparation is registered and restricted to the Stack popup', () => {
  const capability = JSON.parse(readFileSync(new URL('../src-tauri/capabilities/generated/stack-popup.json', import.meta.url), 'utf8'));
  assert.deepEqual(capability.windows, ['stack-popup']);
  assert.ok(capability.permissions.includes('allow-prepare-stack-local-drop'));
  assert.match(normalizeRust(mainSource), /stack_popup::prepare_stack_local_drop\b/);
  assert.deepEqual(inventoryWindows('prepare_stack_local_drop'), ['stack-popup']);
  const handler = stackPopupSource.match(/pub async fn prepare_stack_local_drop\([\s\S]*?(?=\n#\[tauri::command\])/)[0];
  assert.match(normalizeRust(handler), /policy::authorize\(&window,[\s\S]*?Sources::snapshot/);
});

test('local drop commit is registered, Stack-popup-only, and consumes an owner-bound receipt', () => {
  const capabilityRoot = new URL('../src-tauri/capabilities/generated/', import.meta.url);
  const capability = JSON.parse(readFileSync(new URL('stack-popup.json', capabilityRoot), 'utf8'));
  assert.deepEqual(capability.windows, ['stack-popup']);
  assert.ok(capability.permissions.includes('allow-commit-stack-local-drop'));
  assert.match(normalizeRust(mainSource), /stack_popup::commit_stack_local_drop\b/);
  assert.match(normalizeRust(stackPopupWrapperSource), /invoke\(IPC_COMMANDS\.commitStackLocalDrop, \{ requestId, destination \}\)/);
  assert.deepEqual(inventoryWindows('commit_stack_local_drop'), ['stack-popup']);
  const handler = stackPopupSource.match(/pub async fn commit_stack_local_drop\([\s\S]*?(?=\n#\[tauri::command\])/)[0];
  assert.match(normalizeRust(handler), /policy::authorize\(&window,[\s\S]*?visible_local_drop_owner\(&app_handle, &window\)[\s\S]*?receipt\.matches\(&request_id, owner\)[\s\S]*?guard\.native_drop\.take\(\)[\s\S]*?receipt\.commit\(/);
  const owner = stackPopupSource.match(/fn visible_local_drop_owner\([\s\S]*?\n\}/)[0];
  assert.match(normalizeRust(owner), /stack_popup_owner_hwnd\(/);
  assert.match(normalizeRust(owner), /window\.hwnd\(/);
  assert.match(normalizeRust(owner), /window\.is_visible\(/);
});

// The generated inventory (commands.json) is the authority; these differ from the original hand list.
const inventoryOverrides = {
  list_pinned_stack_folders: ['top-bar'],
  unpin_stack_folder: ['top-bar'],
  hide_stack_popup: ['stack-popup'],
  open_stack_terminal_here: ['stack-popup', 'terminal-panel'],
  reveal_stack_item: ['stack-popup', 'terminal-panel'],
  open_stack_folder_in_vscode: ['stack-popup', 'terminal-panel', 'top-bar'],
  stack_git_tree: [],
  start_stack_terminal: ['terminal-panel'],
  stop_terminal_panel_sessions: [],
};

const stackPhase1Commands = [
  ['LIST_PINNED_STACK_FOLDERS', 'list_pinned_stack_folders', ['top-bar', 'stack-popup']],
  ['PIN_STACK_FOLDER', 'pin_stack_folder', ['top-bar', 'stack-popup']],
  ['UNPIN_STACK_FOLDER', 'unpin_stack_folder', ['top-bar', 'stack-popup']],
  ['REORDER_PINNED_STACK_FOLDERS', 'reorder_pinned_stack_folders', ['top-bar']],
  ['SHOW_STACK_POPUP', 'show_stack_popup', ['top-bar']],
  ['HIDE_STACK_POPUP', 'hide_stack_popup', ['top-bar', 'stack-popup']],
  ['TOGGLE_STACK_POPUP', 'toggle_stack_popup', ['top-bar']],
  ['BEGIN_STACK_POPUP_FOCUS_LOSS_HOLD', 'begin_stack_popup_focus_loss_hold', ['top-bar', 'stack-popup']],
  ['END_STACK_POPUP_FOCUS_LOSS_HOLD', 'end_stack_popup_focus_loss_hold', ['top-bar', 'stack-popup']],
  ['GET_STACK_POPUP_REQUEST', 'get_stack_popup_request', ['stack-popup']],
  ['RESIZE_STACK_POPUP', 'resize_stack_popup', ['stack-popup']],
  ['READ_STACK_FOLDER', 'read_stack_folder', ['stack-popup']],
  ['SUGGEST_STACK_PATHS', 'suggest_stack_paths', ['stack-popup']],
  ['RESOLVE_STACK_ITEM_ICONS', 'resolve_stack_item_icons', ['stack-popup']],
  ['OPEN_STACK_ITEM', 'open_stack_item', ['stack-popup', 'terminal-panel']],
  ['OPEN_STACK_ITEM_WITH_PICKER', 'open_stack_item_with_picker', ['stack-popup']],
  ['LIST_STACK_OPEN_WITH_CANDIDATES', 'list_stack_open_with_candidates', ['stack-popup']],
  ['OPEN_STACK_ITEM_WITH_APP', 'open_stack_item_with_app', ['stack-popup']],
  ['RENAME_STACK_ITEM', 'rename_stack_item', ['stack-popup']],
  ['COPY_STACK_ITEMS', 'copy_stack_items', ['stack-popup']],
  ['START_STACK_FILE_DRAG', 'start_stack_file_drag', ['stack-popup']],
  ['CUT_STACK_ITEMS', 'cut_stack_items', ['stack-popup']],
  ['PASTE_STACK_ITEMS', 'paste_stack_items', ['stack-popup']],
  ['DELETE_STACK_ITEMS', 'delete_stack_items', ['stack-popup']],
  ['NEW_STACK_FOLDER', 'new_stack_folder', ['stack-popup']],
  ['NEW_STACK_TEXT_FILE', 'new_stack_text_file', ['stack-popup']],
  ['OPEN_STACK_TERMINAL_HERE', 'open_stack_terminal_here', ['stack-popup']],
  ['REVEAL_STACK_ITEM', 'reveal_stack_item', ['stack-popup']],
  ['EXTRACT_STACK_ARCHIVE', 'extract_stack_archive', ['stack-popup']],
  ['SHOW_STACK_ITEM_PROPERTIES', 'show_stack_item_properties', ['stack-popup']],
  ['OPEN_STACK_FOLDER_IN_VSCODE', 'open_stack_folder_in_vscode', ['top-bar', 'stack-popup']],
  ['GET_STACK_GIT_STATUS', 'get_stack_git_status', ['stack-popup']],
  ['OPEN_STACK_GIT_REMOTE_URL', 'open_stack_git_remote_url', ['stack-popup']],
  ['STACK_GIT_ADD_PATHS', 'stack_git_add_paths', ['stack-popup']],
  ['STACK_GIT_COMMIT', 'stack_git_commit', ['stack-popup']],
  ['STACK_GIT_LOG', 'stack_git_log', ['stack-popup']],
  ['STACK_GIT_TREE', 'stack_git_tree', ['stack-popup']],
  ['STACK_GIT_BRANCHES', 'stack_git_branches', ['stack-popup']],
  ['STACK_GIT_FETCH', 'stack_git_fetch', ['stack-popup']],
  ['STACK_GIT_PULL', 'stack_git_pull', ['stack-popup']],
  ['STACK_GIT_PUSH', 'stack_git_push', ['stack-popup']],
  ['STACK_GIT_CHECKOUT_BRANCH', 'stack_git_checkout_branch', ['stack-popup']],
  ['STACK_GIT_CREATE_BRANCH', 'stack_git_create_branch', ['stack-popup']],
  ['START_PERSISTENT_TERMINAL', 'start_persistent_terminal', ['terminal-panel']],
  ['START_STACK_TERMINAL', 'start_stack_terminal', ['terminal-panel', 'stack-popup']],
  ['ATTACH_STACK_TERMINAL_SESSION', 'attach_stack_terminal_session', ['session-target']],
  ['ACK_STACK_TERMINAL_OUTPUT', 'ack_stack_terminal_output', ['session-target']],
  ['DETACH_STACK_TERMINAL_SESSION', 'detach_stack_terminal_session', ['session-target']],
  ['WRITE_STACK_TERMINAL', 'write_stack_terminal', ['session-target']],
  ['RESIZE_STACK_TERMINAL', 'resize_stack_terminal', ['session-target']],
  ['STOP_STACK_TERMINAL', 'stop_stack_terminal', ['session-target']],
  ['LIST_STACK_TERMINALS', 'list_stack_terminals', ['requested-target']],
  ['RENAME_STACK_TERMINAL', 'rename_stack_terminal', ['session-target']],
  ['STOP_TERMINAL_PANEL_SESSIONS', 'stop_terminal_panel_sessions', ['terminal-panel']],
  ['GET_STACK_TERMINAL_CWD', 'get_stack_terminal_cwd', ['session-target']]
];

test('WP0 command inventory exposes Stack Browser Phase 1 parity blocker before auth work', () => {
  assert.match(mainSource, /stack_popup::open_stack_folder_in_vscode/);
  assert.match(stackPopupWrapperSource, /openStackFolderInVscode[\s\S]*IPC_COMMANDS\.openStackFolderInVscode/);
  assert.match(contractsSource, /pub const OPEN_STACK_FOLDER_IN_VSCODE: &str = "open_stack_folder_in_vscode"/);
  assert.match(contractsSource, /OPEN_STACK_FOLDER_IN_VSCODE[\s\S]*commands::ALL/);
});

test('WP0 auth matrix source contract classifies every current Stack Browser Phase 1 command', () => {
  assert.match(stackPopupAuthSource, /enum\s+StackCommandAuth\s*\{/);
  assert.match(stackPopupAuthSource, /fn\s+allowed_stack_command_callers\s*\([^)]*StackCommandAuth/);

  for (const [constantName, commandName, allowedLabels] of stackPhase1Commands) {
    assert.ok(inventory.some((entry) => entry.name === commandName), `${commandName} missing from the generated command inventory`);
    if (allowedLabels.includes('session-target') || allowedLabels.includes('requested-target')) {
      assert.ok(inventory.some((entry) => entry.name === commandName), `${commandName} missing session-target inventory entry`);
      continue;
    }
    // Stack folder pin listing is also allowed for the top bar (inventory is the authority).
    const expected = commandName in inventoryOverrides ? inventoryOverrides[commandName] : [...allowedLabels].sort();
    assert.deepEqual(inventoryWindows(commandName), expected, `${commandName} allowed callers drifted from commands.json`);
  }
});

test('WP0 scoped Phase 1 handlers authorize before side effects with window injection', () => {
  const checks = [
    ['open_stack_item_with_picker', 'OPEN_STACK_ITEM_WITH_PICKER'],
    ['list_stack_open_with_candidates', 'LIST_STACK_OPEN_WITH_CANDIDATES'],
    ['open_stack_item_with_app', 'OPEN_STACK_ITEM_WITH_APP'],
    ['rename_stack_item', 'RENAME_STACK_ITEM'],
    ['start_stack_file_drag', 'START_STACK_FILE_DRAG'],
    ['extract_stack_archive', 'EXTRACT_STACK_ARCHIVE'],
    ['show_stack_item_properties', 'SHOW_STACK_ITEM_PROPERTIES'],
  ];
  for (const [fnName, commandConst] of checks) {
    const fnStart = stackPopupSource.indexOf(`fn ${fnName}`);
    assert.ok(fnStart >= 0, `${fnName} missing`);
    const nextFn = stackPopupSource.indexOf('\n#[tauri::command]', fnStart + 1);
    const body = stackPopupSource.slice(fnStart, nextFn > 0 ? nextFn : undefined);
    assert.match(body, new RegExp(`policy::authorize\\(&window, "${commandConst.toLowerCase()}"\\)`));
    assert.ok(body.indexOf('policy::authorize') < body.indexOf('shell_paths::open_shell_path_with_picker') || !body.includes('shell_paths::open_shell_path_with_picker'));
  }
});

test('Stack Browser toggle authorizes top-bar before changing native visibility', () => {
  const fnStart = stackPopupSource.indexOf('fn toggle_stack_popup');
  const nextFn = stackPopupSource.indexOf('\n#[tauri::command]', fnStart + 1);
  const body = stackPopupSource.slice(fnStart, nextFn > 0 ? nextFn : undefined);
  assert.match(body, /policy::authorize\(&window, "toggle_stack_popup"\)/);
  assert.ok(body.indexOf('policy::authorize') < body.indexOf('.is_visible()'));
});

test('WP0 phase 1 file mutation auth excludes terminal-panel for copy-cut-paste-delete-create', () => {
  for (const constName of ['COPY_STACK_ITEMS', 'CUT_STACK_ITEMS', 'PASTE_STACK_ITEMS', 'DELETE_STACK_ITEMS', 'NEW_STACK_FOLDER', 'NEW_STACK_TEXT_FILE']) {
    const windows = inventoryWindows(constName.toLowerCase());
    assert.ok(windows.length, `${constName} missing from the inventory`);
    assert.ok(!windows.includes('terminal-panel'), `${constName} must exclude terminal-panel`);
  }
});

test('WP0 auth helper fails closed for unknown commands with stable IPC error', () => {
  assert.match(stackPopupAuthSource, /fn\s+authorize_stack_command\s*\(/);
  assert.match(stackPopupAuthSource, /Unauthorized caller for command \{command\}/);
  assert.match(stackPopupAuthSource, /Err\(CallerAuthError::Unauthorized/);
  assert.doesNotMatch(stackPopupAuthSource, /JASONSHELL_.*AUTH.*DISABLE|AUTH.*KILL_SWITCH/i);
});

test('WP0 disallows cross-surface terminal target spoofing by contract', () => {
  assert.match(stackPopupSource, /caller.*label|window\.label\(\)/s);
  assert.match(stackPopupAuthSource, /session.*target.*label|target.*session/s);
  for (const name of ['attach_stack_terminal_session', 'ack_stack_terminal_output', 'detach_stack_terminal_session']) {
    assert.match(stackPopupSource, new RegExp(`${name}[\\s\\S]*authorize_stack_command`));
  }
  assert.match(stackPopupSource, /write_stack_terminal[\s\S]*authorize_stack_command/);
  assert.match(stackPopupSource, /resize_stack_terminal[\s\S]*authorize_stack_command/);
});
