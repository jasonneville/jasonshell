import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import {
  QUICK_COMMAND_INPUT_DEFAULT_MAX_LENGTH,
  QUICK_COMMAND_INPUT_MAX_LENGTH,
  QUICK_COMMAND_INPUTS_MAX,
  QUICK_COMMAND_INPUT_RESERVED_ENV_NAMES,
  QUICK_COMMAND_INPUT_RESERVED_ENV_PREFIXES,
  derivedEnvName,
  parsePlaceholders,
  renderRunPreview,
  rewriteBlockPlaceholders,
  validateQuickCommandInputs
} from '../dist-tests/lib/quickCommandInputs.js';
import { coerceQuickCommandsSettings } from '../dist-tests/lib/quickCommands.js';

// Parity fixture shared with src-tauri/src/quick_commands/inputs_tests.rs.
const fixture = JSON.parse(readFileSync(new URL('./fixtures/quick-command-inputs.json', import.meta.url), 'utf8'));

// The Rust deserializer (deny_unknown_fields / tagged enum) owns these; the TS mirror rejects them in coerce.
const SHAPE_ERRORS = new Set(['unknown field', 'unknown variant']);

function coerceMessage(entry) {
  try {
    coerceQuickCommandsSettings({ entries: [structuredClone(entry)] });
    return null;
  } catch (error) {
    return String(error.message).toLowerCase();
  }
}

test('fixture is comprehensive', () => {
  assert.ok(fixture.validation.length >= 40);
  assert.ok(fixture.render.length >= 8);
  assert.ok(fixture.parse.length >= 10);
});

test('limits and reserved lists mirror the Rust contract', () => {
  assert.equal(QUICK_COMMAND_INPUTS_MAX, 16);
  assert.equal(QUICK_COMMAND_INPUT_MAX_LENGTH, 4096);
  assert.equal(QUICK_COMMAND_INPUT_DEFAULT_MAX_LENGTH, 1024);
  const names = QUICK_COMMAND_INPUT_RESERVED_ENV_NAMES.map((name) => name.toUpperCase()).sort();
  const expected = [
    'PATH', 'PATHEXT', 'SYSTEMROOT', 'WINDIR', 'SYSTEMDRIVE', 'COMSPEC', 'PSMODULEPATH',
    'PSEXECUTIONPOLICYPREFERENCE', 'TEMP', 'TMP', 'USERPROFILE', 'USERNAME', 'USERDOMAIN', 'HOMEDRIVE',
    'HOMEPATH', 'APPDATA', 'LOCALAPPDATA', 'PROGRAMDATA', 'PROGRAMFILES', 'PROGRAMFILES(X86)',
    'COMMONPROGRAMFILES', 'ALLUSERSPROFILE', 'PUBLIC', 'OS', 'NUMBER_OF_PROCESSORS',
    'PROCESSOR_ARCHITECTURE', 'COMPUTERNAME'
  ].sort();
  assert.deepEqual(names, expected);
  const prefixes = QUICK_COMMAND_INPUT_RESERVED_ENV_PREFIXES.map((prefix) => prefix.toUpperCase()).sort();
  assert.deepEqual(
    prefixes,
    ['PSMODULE', 'POWERSHELL_', '__PS', 'COR_', 'CORECLR_', 'DOTNET_', 'COMPLUS_', 'JASONSHELL', 'WEBVIEW2_', '='].sort()
  );
});

test('parsePlaceholders matches the shared fixture', () => {
  for (const { text, names } of fixture.parse) {
    assert.deepEqual(parsePlaceholders(text), names, `parse ${JSON.stringify(text)}`);
  }
});

test('rewriteBlockPlaceholders uses braced env refs and unescapes doubled braces', () => {
  assert.equal(rewriteBlockPlaceholders('git tag {tag}.zip'), 'git tag ${env:JS_INPUT_TAG}.zip');
  assert.equal(rewriteBlockPlaceholders('echo {{x}'), 'echo {x}');
  assert.equal(rewriteBlockPlaceholders('echo { 1 } {} ${env:FOO}'), 'echo { 1 } {} ${env:FOO}');
  assert.equal(derivedEnvName('my_name_2'), 'JS_INPUT_MY_NAME_2');
});

for (const [index, testCase] of fixture.validation.entries()) {
  test(`validation fixture ${index}: ${testCase.name}`, () => {
    const viaCoerce = coerceMessage(testCase.entry);
    if (testCase.expect.ok) {
      assert.equal(viaCoerce, null, `coerce must accept: ${viaCoerce}`);
      assert.equal(validateQuickCommandInputs(testCase.entry), null);
      return;
    }
    const fragment = testCase.expect.error.toLowerCase();
    assert.notEqual(viaCoerce, null, 'coerce must reject');
    assert.ok(viaCoerce.includes(fragment), `coerce error ${JSON.stringify(viaCoerce)} should include ${JSON.stringify(fragment)}`);
    if (!SHAPE_ERRORS.has(fragment)) {
      const direct = validateQuickCommandInputs(testCase.entry);
      assert.equal(typeof direct, 'string', 'validateQuickCommandInputs returns the first error message');
      assert.ok(direct.toLowerCase().includes(fragment), `direct error ${JSON.stringify(direct)} should include ${JSON.stringify(fragment)}`);
    }
  });
}

test('validation errors keep the stable per-input prefix', () => {
  const message = validateQuickCommandInputs({
    id: 'qc', label: 'QC', mode: 'commandBlock', targetPath: '', args: [], commands: ['echo hi'], cwd: null, artifactLocation: null,
    inputs: [{ kind: 'text', name: 'Bad Name', label: 'x', required: false }]
  });
  assert.match(message.toLowerCase(), /^quick command 'qc' input 'bad name': /u);
});

for (const [index, testCase] of fixture.render.entries()) {
  test(`render fixture ${index}: ${testCase.name}`, () => {
    assert.equal(coerceMessage(testCase.entry), null, 'entry must validate');
    const preview = renderRunPreview(testCase.entry, testCase.values);
    assert.deepEqual(preview.commands, testCase.expect.commands);
    assert.deepEqual(preview.args, testCase.expect.args);
    assert.equal(preview.env.length, testCase.expect.env.length);
    testCase.expect.env.forEach((wanted, position) => {
      const actual = preview.env[position];
      assert.equal(actual.name, wanted.name);
      assert.equal(actual.secret, wanted.secret);
      if (wanted.secret) {
        assert.equal(actual.value, null, 'secret values never appear in the preview');
      } else {
        assert.equal(actual.value, wanted.value);
      }
    });
  });
}

test('preview never leaks a secret value anywhere in its serialized form', () => {
  const entry = fixture.render[0].entry;
  const preview = renderRunPreview(entry, { tag: 'v1', my_name: 'bob', pw: 'hunter2-value', key: 'k3y-value' });
  const json = JSON.stringify(preview);
  assert.ok(!json.includes('hunter2-value'));
  assert.ok(!json.includes('k3y-value'));
});
