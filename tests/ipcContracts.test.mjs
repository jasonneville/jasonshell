// Structured guards for the generated IPC contract (src/ipc/bindings.ts <- src-tauri/ipc/commands.json,
// src-tauri/ipc/windows.json, src-tauri/src/contracts.rs). TypeScript AST, JSON and Svelte AST only:
// nothing here matches source text with a regular expression.
import assert from 'node:assert/strict';
import { readdirSync, readFileSync, statSync } from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { parse as parseSvelte } from 'svelte/compiler';
import ts from 'typescript';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const src = path.join(root, 'src');
const tauriDir = path.join(root, 'src-tauri');
const readJson = (file) => JSON.parse(readFileSync(file, 'utf8'));
const commands = readJson(path.join(tauriDir, 'ipc', 'commands.json'));
const windows = readJson(path.join(tauriDir, 'ipc', 'windows.json'));

function walk(dir, out = []) {
  for (const name of readdirSync(dir)) {
    const full = path.join(dir, name);
    if (statSync(full).isDirectory()) walk(full, out);
    else out.push(full);
  }
  return out;
}

const rel = (file) => path.relative(root, file).replaceAll('\\', '/');
const isIpcFile = (file) => rel(file).startsWith('src/ipc/');

/** TypeScript source files of every script in a .ts or .svelte file. */
function scripts(file) {
  const text = readFileSync(file, 'utf8');
  if (file.endsWith('.ts')) return [ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS)];
  if (!file.endsWith('.svelte')) return [];
  const ast = parseSvelte(text, { modern: true });
  return [ast.instance, ast.module]
    .filter(Boolean)
    .map((script) => ts.createSourceFile(file, text.slice(script.content.start, script.content.end), ts.ScriptTarget.Latest, true, ts.ScriptKind.TS));
}

const sourceFiles = walk(src).filter((file) => file.endsWith('.ts') || file.endsWith('.svelte'));

function visit(node, callback) {
  callback(node);
  ts.forEachChild(node, (child) => visit(child, callback));
}

function moduleSpecifiers(sourceFile) {
  const found = [];
  visit(sourceFile, (node) => {
    if (ts.isImportDeclaration(node) && ts.isStringLiteral(node.moduleSpecifier)) {
      found.push({ specifier: node.moduleSpecifier.text, node });
    } else if (ts.isExportDeclaration(node) && node.moduleSpecifier && ts.isStringLiteral(node.moduleSpecifier)) {
      found.push({ specifier: node.moduleSpecifier.text, node });
    } else if (ts.isCallExpression(node) && node.expression.kind === ts.SyntaxKind.ImportKeyword && ts.isStringLiteralLike(node.arguments[0])) {
      found.push({ specifier: node.arguments[0].text, node });
    }
  });
  return found;
}

test('direct @tauri-apps/api/core imports live only under src/ipc (single invoke wrapper)', () => {
  const offenders = [];
  for (const file of sourceFiles.filter((file) => !isIpcFile(file))) {
    for (const sourceFile of scripts(file)) {
      for (const { specifier } of moduleSpecifiers(sourceFile)) {
        if (specifier === '@tauri-apps/api/core' || specifier.startsWith('@tauri-apps/api/core/')) offenders.push(rel(file));
      }
    }
  }
  assert.deepEqual(offenders, [], 'import invoke from src/ipc/invoke (or Channel from src/ipc/channel)');
});

test('renderers never import emit or emitTo (cross-window notifications go through the Rust relay)', () => {
  const offenders = [];
  for (const file of sourceFiles) {
    for (const sourceFile of scripts(file)) {
      for (const { specifier, node } of moduleSpecifiers(sourceFile)) {
        if (specifier !== '@tauri-apps/api/event' || !ts.isImportDeclaration(node)) continue;
        const named = node.importClause?.namedBindings;
        if (named && ts.isNamedImports(named)) {
          for (const element of named.elements) {
            const imported = (element.propertyName ?? element.name).text;
            if (imported === 'emit' || imported === 'emitTo') offenders.push(`${rel(file)}: ${imported}`);
          }
        }
      }
    }
  }
  assert.deepEqual(offenders, []);
});

const generated = readFileSync(path.join(src, 'ipc', 'bindings.ts'), 'utf8');
const bindingsFile = ts.createSourceFile('bindings.ts', generated, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);

function objectLiteralOf(name) {
  let found = null;
  visit(bindingsFile, (node) => {
    if (ts.isVariableDeclaration(node) && node.name.getText() === name && node.initializer) {
      let initializer = node.initializer;
      if (ts.isAsExpression(initializer)) initializer = initializer.expression;
      if (ts.isObjectLiteralExpression(initializer)) found = initializer;
    }
  });
  assert.ok(found, `${name} is generated in bindings.ts`);
  return found;
}

function entriesOf(literal) {
  return literal.properties.map((property) => {
    const key = property.name.kind === ts.SyntaxKind.StringLiteral ? property.name.text : property.name.getText();
    return [key, property.initializer];
  });
}

const generatedEvents = new Map(entriesOf(objectLiteralOf('EVENTS')).map(([key, value]) => [key, value.text]));
const generatedCommandNames = new Map(entriesOf(objectLiteralOf('COMMAND_NAMES')).map(([key, value]) => [key, value.text]));

test('no event-name literal outside src/ipc: every event name comes from the generated inventory', () => {
  const names = new Set(generatedEvents.values());
  const offenders = [];
  for (const file of sourceFiles.filter((file) => !isIpcFile(file))) {
    for (const sourceFile of scripts(file)) {
      visit(sourceFile, (node) => {
        if ((ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) && names.has(node.text)) {
          offenders.push(`${rel(file)}: ${node.text}`);
        }
      });
    }
  }
  assert.deepEqual(offenders, [], 'use EVENTS / IPC_EVENTS from src/ipc/events');
});

test('IPC_COMMANDS and IPC_EVENTS are derived from the generated inventory, never hand lists', () => {
  const commandsSource = ts.createSourceFile('commands.ts', readFileSync(path.join(src, 'ipc', 'commands.ts'), 'utf8'), ts.ScriptTarget.Latest, true);
  const literals = [];
  visit(commandsSource, (node) => {
    if (ts.isStringLiteral(node) && /^[a-z]+(_[a-z0-9]+)+$/.test(node.text)) literals.push(node.text);
  });
  assert.deepEqual(literals, [], 'commands.ts must not list command names');
  const eventsSource = ts.createSourceFile('events.ts', readFileSync(path.join(src, 'ipc', 'events.ts'), 'utf8'), ts.ScriptTarget.Latest, true);
  const eventLiterals = [];
  visit(eventsSource, (node) => {
    if (ts.isStringLiteral(node) && /^[a-z-]+:[a-z_-]+$/.test(node.text)) eventLiterals.push(node.text);
  });
  assert.deepEqual(eventLiterals, [], 'events.ts must not list event names');
});

test('generated command names match the inventory exactly', () => {
  assert.deepEqual([...generatedCommandNames.values()].sort(), commands.map((command) => command.name).sort());
  const camel = (name) => name.replace(/_([a-z0-9])/g, (_, letter) => letter.toUpperCase());
  for (const [key, name] of generatedCommandNames) assert.equal(key, camel(name));
});

test('every registered command is typed in the bindings or documented as a raw response', () => {
  const typed = new Set();
  visit(bindingsFile, (node) => {
    if (ts.isCallExpression(node) && node.expression.getText() === '__TAURI_INVOKE' && ts.isStringLiteral(node.arguments[0])) typed.add(node.arguments[0].text);
  });
  for (const command of commands) {
    if (command.raw_response) assert.ok(!typed.has(command.name), `${command.name} is raw: typed by hand in src/ipc/rawCommands.ts`);
    else assert.ok(typed.has(command.name), `${command.name} missing from bindings.ts`);
  }
});

test('IpcError codes in invoke.ts equal the Rust codes exported in the bindings', () => {
  let rustCodes = null;
  visit(bindingsFile, (node) => {
    if (ts.isTypeAliasDeclaration(node) && node.name.text === 'IpcErrorCode' && ts.isUnionTypeNode(node.type)) {
      rustCodes = node.type.types.map((member) => member.literal.text);
    }
  });
  assert.ok(rustCodes, 'IpcErrorCode is exported in the bindings');
  const invokeSource = ts.createSourceFile('invoke.ts', readFileSync(path.join(src, 'ipc', 'invoke.ts'), 'utf8'), ts.ScriptTarget.Latest, true);
  let tsCodes = null;
  visit(invokeSource, (node) => {
    if (ts.isVariableDeclaration(node) && node.name.getText() === 'IPC_ERROR_CODES') {
      let initializer = node.initializer;
      if (ts.isAsExpression(initializer)) initializer = initializer.expression;
      tsCodes = initializer.elements.map((element) => element.text);
    }
  });
  assert.deepEqual([...tsCodes].sort(), [...rustCodes].sort());
});

// ---- capabilities -----------------------------------------------------------------------------

const capabilityDir = path.join(tauriDir, 'capabilities');
const generatedDir = path.join(capabilityDir, 'generated');
const labelFile = (label) => `${label.replace(/-\*$/, '')}.json`;
const permissionId = (command) => `allow-${command.replaceAll('_', '-')}`;

test('capabilities are generated only: no hand-written capability file remains', () => {
  const handWritten = readdirSync(capabilityDir).filter((name) => statSync(path.join(capabilityDir, name)).isFile());
  assert.deepEqual(handWritten, []);
});

test('generated capabilities grant exactly the commands.json windows plus the core permissions in windows.json', () => {
  const expected = new Map();
  for (const command of commands) {
    for (const label of command.windows) {
      if (!expected.has(label)) expected.set(label, new Set());
      expected.get(label).add(permissionId(command.name));
    }
  }
  const files = readdirSync(generatedDir).sort();
  const labels = new Set([...expected.keys(), ...Object.entries(windows).filter(([, entry]) => entry.core.length).map(([label]) => label)]);
  assert.deepEqual(files, [...labels].map(labelFile).sort(), 'one generated capability per window that holds any grant');
  for (const label of labels) {
    const capability = readJson(path.join(generatedDir, labelFile(label)));
    assert.deepEqual(capability.windows, [label]);
    assert.equal(capability.local, true);
    assert.equal(capability.remote, undefined, 'remote origins are denied: no remote block');
    const want = new Set([...(expected.get(label) ?? []), ...(windows[label]?.core ?? [])]);
    assert.deepEqual(new Set(capability.permissions), want, `${label} permissions`);
    assert.equal(capability.permissions.length, want.size, `${label} lists each permission once`);
  }
});

test('no renderer holds core:default, a *:default set or an emit permission', () => {
  for (const file of readdirSync(generatedDir)) {
    const capability = readJson(path.join(generatedDir, file));
    for (const permission of capability.permissions) {
      assert.ok(!/(^|:)default$/.test(permission), `${file}: ${permission}`);
      assert.ok(!/emit/.test(permission), `${file}: ${permission}`);
      assert.ok(permission.startsWith('allow-') || /^core:(event|window):allow-/.test(permission), `${file}: ${permission}`);
    }
  }
  for (const entry of Object.values(windows)) {
    for (const permission of entry.core) assert.ok(!/default|emit/.test(permission), permission);
  }
});

test('a command without window grants documents why it stays registered', () => {
  for (const command of commands.filter((entry) => entry.windows.length === 0)) {
    assert.ok(command.contract && command.contract.length >= 16, `${command.name} needs a contract note`);
    for (const file of readdirSync(generatedDir)) {
      assert.ok(!readJson(path.join(generatedDir, file)).permissions.includes(permissionId(command.name)), `${command.name} granted in ${file}`);
    }
  }
});

test('dynamic snip windows keep their globs and hold only snip commands plus event listening', () => {
  for (const label of ['snip-overlay-*', 'snip-preview-*']) {
    const capability = readJson(path.join(generatedDir, labelFile(label)));
    assert.deepEqual(capability.windows, [label]);
    const snip = new Set(commands.filter((command) => command.path.startsWith('snipping::')).map((command) => permissionId(command.name)));
    for (const permission of capability.permissions) {
      assert.ok(snip.has(permission) || permission === 'core:event:allow-listen' || permission === 'core:event:allow-unlisten', permission);
    }
  }
});

test('get_network_details is a top-bar-only async command (hover card details; never on a shared or feed surface)', () => {
  const entry = commands.find((command) => command.name === 'get_network_details');
  assert.ok(entry, 'get_network_details is registered in src-tauri/ipc/commands.json');
  assert.deepEqual(entry.windows, ['top-bar']);
  assert.equal(entry.thread, 'async');
  assert.equal(entry.path, 'system_status::get_network_details');
  assert.ok(!entry.raw_response, 'typed in the generated bindings');
  const capability = readJson(path.join(generatedDir, labelFile('top-bar')));
  assert.ok(capability.permissions.includes(permissionId('get_network_details')), 'top-bar capability grants it');
  for (const file of readdirSync(generatedDir).filter((name) => name !== labelFile('top-bar'))) {
    assert.ok(!readJson(path.join(generatedDir, file)).permissions.includes(permissionId('get_network_details')), `${file} must not hold it`);
  }
  assert.equal(generatedCommandNames.get('getNetworkDetails'), 'get_network_details');
});

test('show_network_card and hide_network_card are top-bar-only and the network-card window holds no data command', () => {
  for (const name of ['show_network_card', 'hide_network_card']) {
    const entry = commands.find((command) => command.name === name);
    assert.ok(entry, `${name} is registered in src-tauri/ipc/commands.json`);
    assert.deepEqual(entry.windows, ['top-bar'], name);
    assert.equal(entry.path, `network_card::${name}`);
    assert.ok(!entry.raw_response, `${name} typed in the generated bindings`);
    assert.ok(readJson(path.join(generatedDir, labelFile('top-bar'))).permissions.includes(permissionId(name)), `${name} granted to the top bar`);
  }
  assert.equal(commands.find((command) => command.name === 'show_network_card').thread, 'async');
  const held = readJson(path.join(generatedDir, labelFile('network-card'))).permissions;
  assert.deepEqual(new Set(held), new Set(['allow-surface-ready', 'allow-subscribe-state', 'allow-ack-state', 'allow-unsubscribe-state', 'allow-fit-network-card', 'allow-relay-shell-event', 'core:event:allow-listen', 'core:event:allow-unlisten']));
  assert.equal(generatedCommandNames.get('showNetworkCard'), 'show_network_card');
  assert.equal(generatedCommandNames.get('hideNetworkCard'), 'hide_network_card');
});

test('fit_network_card is callable only from the network-card window and relay_shell_event admits the card without widening anything else', () => {
  const fit = commands.find((command) => command.name === 'fit_network_card');
  assert.ok(fit, 'fit_network_card is registered in src-tauri/ipc/commands.json');
  assert.deepEqual(fit.windows, ['network-card']);
  assert.equal(fit.path, 'network_card::fit_network_card');
  assert.ok(fit.thread, 'thread declared');
  assert.ok(!fit.raw_response);
  assert.equal(generatedCommandNames.get('fitNetworkCard'), 'fit_network_card');
  assert.ok(!readJson(path.join(generatedDir, labelFile('top-bar'))).permissions.includes(permissionId('fit_network_card')), 'the top bar cannot resize the card');
  const relay = commands.find((command) => command.name === 'relay_shell_event');
  assert.ok(relay.windows.includes('network-card') && relay.windows.includes('top-bar'));
  for (const label of ['bottom-bar', 'task-preview', 'tray-panel', 'search-panel']) assert.ok(relay.windows.includes(label), `${label} keeps the relay`);
});

test('prewarm_panel (menu open latency) is an async typed command granted to exactly the top bar and the bottom bar', () => {
  const entry = commands.find((command) => command.name === 'prewarm_panel');
  assert.ok(entry, 'prewarm_panel is registered in src-tauri/ipc/commands.json');
  assert.deepEqual([...entry.windows].sort(), ['bottom-bar', 'top-bar']);
  assert.equal(entry.thread, 'async');
  assert.ok(entry.path.endsWith('::prewarm_panel'), entry.path);
  assert.ok(!entry.raw_response, 'typed in the generated bindings');
  for (const file of readdirSync(generatedDir)) {
    const label = file.replace(/\.json$/, '');
    const granted = readJson(path.join(generatedDir, file)).permissions.includes(permissionId('prewarm_panel'));
    assert.equal(granted, label === 'top-bar' || label === 'bottom-bar', `${file}: only the two bars warm a panel`);
  }
  assert.equal(generatedCommandNames.get('prewarmPanel'), 'prewarm_panel');
});
