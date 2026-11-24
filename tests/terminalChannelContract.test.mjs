import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { COMMAND_NAMES, EVENTS } from '../dist-tests/ipc/bindings.js';

// Structured contract checks only (JSON inventory, generated capability, generated bindings):
// the Rust half is covered by `stack_popup::terminal_stream` and `stack_popup::terminal` unit tests,
// the renderer half by terminalChannelTransport.test.mjs and the component suites.
const readJson = (path) => JSON.parse(readFileSync(new URL(`../${path}`, import.meta.url), 'utf8'));
const inventory = readJson('src-tauri/ipc/commands.json');
const capability = readJson('src-tauri/capabilities/generated/terminal-panel.json');

test('terminal output Channel commands are granted to the terminal panel only', () => {
  for (const name of ['attach_stack_terminal_session', 'ack_stack_terminal_output', 'detach_stack_terminal_session']) {
    const entry = inventory.find((candidate) => candidate.name === name);
    assert.ok(entry, `${name} is in the command inventory`);
    assert.deepEqual(entry.windows, ['terminal-panel']);
    assert.ok(Object.values(COMMAND_NAMES).includes(name), `${name} is in the generated bindings`);
    assert.ok(capability.permissions.includes(`allow-${name.replaceAll('_', '-')}`), `${name} granted`);
  }
});

test('polling and legacy read commands are gone from inventory, bindings and capabilities', () => {
  for (const name of ['poll_stack_terminal_session', 'read_stack_terminal']) {
    assert.equal(inventory.some((entry) => entry.name === name), false);
    assert.equal(Object.values(COMMAND_NAMES).includes(name), false);
    assert.equal(capability.permissions.includes(`allow-${name.replaceAll('_', '-')}`), false);
  }
});

test('terminal output and cwd travel on the Channel; only the low-volume closed event remains', () => {
  const events = Object.values(EVENTS);
  assert.ok(events.includes('stack-terminal:closed'));
  assert.equal(events.includes('stack-terminal:output'), false);
  assert.equal(events.includes('stack-terminal:cwd'), false);
});
