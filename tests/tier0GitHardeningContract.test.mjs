import assert from 'node:assert/strict';
import test from 'node:test';
import { functionBody, productionPart, readRust } from './support/rustSource.mjs';

// SEC-03 / RS-14 source contracts for call sites that cannot be unit-driven
// without spawning git. Pure arg/cap behaviour lives in
// src-tauri/src/stack_popup/git_tier0_tests.rs. All matches run on
// comment-stripped production code.
const gitStatus = productionPart(readRust('src-tauri/src/stack_popup/git_status.rs'));
const terminal = productionPart(readRust('src-tauri/src/stack_popup/terminal.rs'));

test('run_git_command delegates with the shared stdout cap; the capped/ungated path hardens argv and gates first', () => {
  const body = functionBody(gitStatus, 'run_git_command');
  assert.ok(body, 'run_git_command body not found');
  assert.match(body, /run_git_command_capped\([^)]*GIT_STDOUT_CAP_BYTES\s*\)/);
  const capped = functionBody(gitStatus, 'run_git_command_capped');
  assert.ok(capped, 'run_git_command_capped body not found');
  const gate = capped.indexOf('require_trusted(');
  const spawn = capped.indexOf('run_git_command_ungated(');
  assert.match(capped, /GitRunMode::LocalMutation \| GitRunMode::Remote/);
  assert.ok(gate >= 0 && spawn > gate, 'trust gate must run before the spawn');
  const ungated = functionBody(gitStatus, 'run_git_command_ungated');
  assert.ok(ungated, 'run_git_command_ungated body not found');
  assert.match(ungated, /hardened_git_args\(/);
  assert.match(ungated, /stdout_cap:\s*stdout_cap_or\(default_stdout_cap\)/);
  assert.ok(!/stdout_cap:\s*64 \* 1024/.test(ungated), 'stdout cap must no longer be 64 KiB');
});

test('git_stdout_bytes surfaces truncation as an error', () => {
  const body = functionBody(gitStatus, 'git_stdout_bytes');
  assert.ok(body, 'git_stdout_bytes body not found');
  assert.match(body, /ensure_stdout_complete\(/);
});

test('trusted git discovery goes through the pure git_candidate_paths seam', () => {
  const body = functionBody(gitStatus, 'git_candidates');
  assert.ok(body, 'git_candidates body not found');
  assert.match(body, /git_candidate_paths\(/);
});

test('terminal prompt integration never runs bare git subcommands', () => {
  assert.ok(
    !/\bgit (rev-parse|symbolic-ref|status)\b/.test(terminal),
    'prompt script must call git with -c core.fsmonitor=false (e.g. via a hardened args splat)',
  );
  assert.match(terminal, /core\.fsmonitor=false/);
});
