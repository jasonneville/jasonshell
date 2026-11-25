import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import * as nsh from '../scripts/release/nshModel.mjs';

// Tier 3 item 5: installer/uninstaller hook behaviour, tested structurally. `nshModel.parse` tokenises an NSIS script
// into { macros, defines, includes } (see the contract); the tests assert the ORDER and SHAPE of commands, not source
// text. The runtime half of the protocol (exit codes, bounded wait, never kill) is tested in Rust:
// src-tauri/tests/installer_exit_request.rs.
const TAURI_DIR = fileURLToPath(new URL('../src-tauri/', import.meta.url));
const FLAG = '--internal-installer-exit-request';
const CONFIRMED = '--confirmed';
const conf = JSON.parse(readFileSync(join(TAURI_DIR, 'tauri.conf.json'), 'utf8'));
const hooksPath = join(TAURI_DIR, conf.bundle.windows.nsis.installerHooks);
const script = JSON.parse(JSON.stringify(nsh.parse(readFileSync(hooksPath, 'utf8')))); // plain data: assertions below are structural
const flat = (op) => [op.command, ...op.args].join(' ').toLowerCase();
const allOps = Object.values(script.macros).flat();

const firstIndex = (ops, predicate) => ops.findIndex(predicate);
const isProbe = (op) => op.command === 'execwait' && String(op.args[0]).includes(FLAG) && !String(op.args[0]).includes(CONFIRMED);
const isConfirmed = (op) => op.command === 'execwait' && String(op.args[0]).includes(FLAG) && String(op.args[0]).includes(CONFIRMED);
const isPrompt = (op) => op.command === 'messagebox' && op.args.some((arg) => String(arg).includes('MB_YESNO'));

test('parse: macros, commands (case-folded), quoted args, comments and line continuations', () => {
  const parsed = nsh.parse([
    '; comment',
    '!macro NSIS_HOOK_TEST',
    '  IfSilent done 0 ; trailing comment',
    '  ExecWait \'"$INSTDIR\\app.exe" --flag\' $0',
    '  MessageBox MB_YESNO|MB_ICONQUESTION "Close it?" \\',
    '    IDYES yes IDNO no',
    '  ${If} $0 = 10',
    '    Abort',
    '  ${EndIf}',
    'done:',
    '!macroend',
    '!define NAME "value"',
    '!include "other.nsh"',
    '',
  ].join('\n'));
  assert.deepEqual(Object.keys(parsed.macros), ['NSIS_HOOK_TEST']);
  const ops = parsed.macros.NSIS_HOOK_TEST;
  assert.deepEqual(ops.map((op) => op.command), ['ifsilent', 'execwait', 'messagebox', '${if}', 'abort', '${endif}', 'label']);
  assert.deepEqual(ops[1].args, ['"$INSTDIR\\app.exe" --flag', '$0']);
  assert.deepEqual(ops[2].args, ['MB_YESNO|MB_ICONQUESTION', 'Close it?', 'IDYES', 'yes', 'IDNO', 'no']);
  assert.deepEqual(ops[3].args, ['$0', '=', '10']);
  assert.deepEqual(ops[6].args, ['done']);
  assert.equal(parsed.defines.NAME, 'value');
  assert.deepEqual(parsed.includes, ['other.nsh']);
});

test('parse: an unterminated macro is an error, not a silently empty hook', () => {
  assert.throws(() => nsh.parse('!macro BROKEN\n  Abort\n'), (error) => error.name === 'NshParseError');
});

test('both hooks Tauri expects exist: PREINSTALL and PREUNINSTALL', () => {
  assert.ok(Array.isArray(script.macros.NSIS_HOOK_PREINSTALL) && script.macros.NSIS_HOOK_PREINSTALL.length > 0);
  assert.ok(Array.isArray(script.macros.NSIS_HOOK_PREUNINSTALL) && script.macros.NSIS_HOOK_PREUNINSTALL.length > 0);
});

for (const name of ['NSIS_HOOK_PREINSTALL', 'NSIS_HOOK_PREUNINSTALL']) {
  test(`${name}: probe first, confirmation only in an interactive UI, then the confirmed exit request, else Abort`, () => {
    const ops = script.macros[name];
    const probe = firstIndex(ops, isProbe);
    const silentGate = firstIndex(ops, (op) => op.command === 'ifsilent' || flat(op).includes('$passivemode'));
    const prompt = firstIndex(ops, isPrompt);
    const confirmed = firstIndex(ops, isConfirmed);
    assert.ok(probe >= 0, 'probe ExecWait of the installed exe');
    assert.ok(silentGate > probe, 'silent/passive installs are detected after the probe');
    assert.ok(prompt > silentGate, 'the user is asked (MB_YESNO) only after the silent/passive gate');
    assert.ok(confirmed > prompt, 'the confirmed request runs only after the prompt');
    assert.equal(ops.filter(isConfirmed).length, 1, 'exactly one confirmed request');
    assert.ok(ops.filter((op) => op.command === 'abort').length >= 3, 'every refusal path aborts (needs-confirmation in silent mode, user said no, helper failure)');
    const needsConfirmation = ops.findIndex((op, index) => index > probe && index < prompt && op.args.map(String).includes('10'));
    assert.ok(needsConfirmation > probe, 'exit code 10 (needs confirmation) is branched on before prompting');
    for (const op of [ops[probe], ops[confirmed]]) {
      assert.ok(String(op.args[0]).startsWith('"$INSTDIR\\jason-shell.exe" '), 'runs the installed shell image');
      assert.ok(/^\$\d|^\$R\d/.test(String(op.args[1])), 'exit code is captured into a register');
    }
  });
}

test('PREINSTALL skips the probe when no shell is installed yet (fresh install)', () => {
  const ops = script.macros.NSIS_HOOK_PREINSTALL;
  const guard = firstIndex(ops, (op) => op.command === 'iffileexists' && String(op.args[0]).includes('jason-shell.exe'));
  assert.ok(guard >= 0 && guard < firstIndex(ops, isProbe), 'IfFileExists guard precedes the probe');
});

test('PREUNINSTALL keeps user data: the Delete app data checkbox is forced off before the stock template acts on it', () => {
  const ops = script.macros.NSIS_HOOK_PREUNINSTALL;
  const forced = ops.find((op) => op.command === 'strcpy' && op.args[0] === '$DeleteAppDataCheckboxState');
  assert.ok(forced, 'StrCpy $DeleteAppDataCheckboxState 0');
  assert.equal(forced.args[1], '0');
  // The stock template runs this hook before it evaluates $DeleteAppDataCheckboxState, so any position works.
});

test('the installer never kills: no taskkill, TerminateProcess, Stop-Process, wmic, nsis_tauri_utils kill calls', () => {
  assert.ok(allOps.length > 0);
  for (const op of allOps) {
    const line = flat(op);
    for (const banned of ['taskkill', 'killprocess', 'terminateprocess', 'stop-process', 'wmic', 'ntsd', 'pskill']) {
      assert.ok(!line.includes(banned), `${banned} in: ${line}`);
    }
  }
});

test('the installer never starts the shell, registers autostart or deletes user data from its hooks', () => {
  for (const op of allOps) {
    const line = flat(op);
    assert.ok(!['exec', 'execshell', 'execshellwait', 'nsis_tauri_utils::runasuser'].includes(op.command), `launching: ${line}`);
    if (op.command === 'execwait') assert.ok(String(op.args[0]).includes(FLAG), `ExecWait is only for the exit-request helper: ${line}`);
    assert.ok(!(op.command === 'writeregstr' && line.includes('currentversion\\run')), `autostart registration: ${line}`);
    assert.ok(!(op.command === 'writeregstr' && line.includes('\\run')), `autostart registration: ${line}`);
    if (op.command === 'rmdir' || op.command === 'delete') {
      assert.ok(!line.includes('$localappdata') && !line.includes('$appdata') && !line.includes('model'), `deleting user data: ${line}`);
    }
  }
});

test('hooks that exist beyond the two required ones stay inside the same rules (POSTINSTALL/POSTUNINSTALL are optional)', () => {
  for (const name of Object.keys(script.macros)) {
    assert.ok(/^NSIS_HOOK_(PRE|POST)(UN)?INSTALL$/.test(name), `unexpected macro ${name}`);
  }
});

for (const name of ['NSIS_HOOK_PREINSTALL', 'NSIS_HOOK_PREUNINSTALL']) {
  test(`${name}: a helper that cannot even start (missing exe, access denied) aborts instead of continuing`, () => {
    const ops = script.macros[name];
    const waits = ops.map((op, index) => ({ op, index })).filter(({ op }) => op.command === 'execwait');
    assert.equal(waits.length, 2, 'probe and confirmed request');
    for (const { index } of waits) {
      assert.equal(ops[index - 1].command, 'clearerrors', 'errors are cleared right before ExecWait so a stale flag cannot hide a failure');
      const check = ops[index + 1];
      assert.equal(check.command, 'iferrors', 'ExecWait failure to launch is checked immediately');
      const target = ops.findIndex((op) => op.command === 'label' && op.args[0] === check.args[0]);
      assert.ok(target >= 0, 'the error branch lands on a label inside the hook');
      const next = ops.slice(target + 1).find((op) => op.command === 'label' || op.command === 'abort');
      assert.equal(next?.command, 'abort', 'the error label leads to Abort, not to the stock kill macro');
      assert.equal(check.args[1], '0', 'no-error falls through');
    }
  });

  test(`${name}: the exit code is only ever compared with 0 (success) and 10 (needs confirmation); everything else is a refusal`, () => {
    const ops = script.macros[name];
    const compared = ops.filter((op) => op.command === '${if}' && op.args[0] === '$0').map((op) => `${op.args[1]} ${op.args[2]}`);
    assert.ok(compared.includes('= 0'), 'success branch');
    assert.ok(compared.includes('<> 10'), 'anything but 10 after a non-zero exit is a refusal');
    assert.ok(!compared.some((entry) => /^(=|<>) (?!0$|10$)/.test(entry) && !entry.endsWith(' 0')), 'no other exit code is treated as success');
  });
}

for (const name of ['NSIS_HOOK_PREINSTALL', 'NSIS_HOOK_PREUNINSTALL']) {
  test(`${name}: every proceeding path (fresh-install skip, probe 0, confirmed 0) ends in a by-name process check that aborts`, () => {
    const ops = script.macros[name];
    const labels = ops.map((op, index) => ({ op, index })).filter(({ op }) => op.command === 'label');
    const done = labels.at(-1);
    assert.ok(done.op.args[0].includes('done'), 'the last label is the common "done" exit');
    const proceeding = ops.filter((op) => op.command === 'goto' && op.args[0] === done.op.args[0]);
    assert.ok(proceeding.length >= 1, 'successful paths converge on the done label');
    const tail = ops.slice(done.index + 1);
    assert.deepEqual(tail.map((op) => op.command), ['nsis_tauri_utils::findprocesscurrentuser', 'pop', '${if}', 'abort', '${endif}'], 'nothing but the guard follows the common exit');
    assert.deepEqual(tail[0].args, ['jason-shell.exe'], 'the stock macro kills by this exact name, so this exact name is what must be absent');
    assert.deepEqual(tail[1].args, ['$R0']);
    assert.deepEqual(tail[2].args, ['$R0', '=', '0'], 'FindProcess returns 0 when a process was found');
    assert.ok(tail[3].args[0].includes('Nothing was force-closed'), 'the refusal says nothing was killed');
  });

  test(`${name}: no path can reach the stock kill macro except through the guard (no Return/Goto past it)`, () => {
    const ops = script.macros[name];
    const doneIndex = ops.map((op, index) => ({ op, index })).filter(({ op }) => op.command === 'label').at(-1).index;
    for (const [index, op] of ops.entries()) {
      assert.ok(!['return', 'quit', 'sectionend'].includes(op.command), `${op.command} would skip the guard`);
      if (index > doneIndex) continue;
      if (op.command === 'goto' || op.command === 'iferrors' || op.command === 'ifsilent' || op.command === 'iffileexists') {
        const targets = op.args.filter((arg) => arg.startsWith('jasonshell_'));
        for (const target of targets) assert.ok(ops.some((candidate) => candidate.command === 'label' && candidate.args[0] === target), `${target} is a label inside the hook`);
      }
    }
  });
}
