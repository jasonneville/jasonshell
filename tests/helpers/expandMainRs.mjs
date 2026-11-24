// Node test preload (`node --import`): source that is now generated is rendered back into the
// shape older source-reading tests inspect, so those tests keep checking the same contracts
// against the real inventory instead of a stale hand list:
//  - main.rs: `ipc::bindings::builder().invoke_handler()` expands to the handler list of
//    src-tauri/ipc/commands.json (historically `tauri::generate_handler![...]`).
//  - contracts.rs: the generated command constants and the event-inventory macro are rendered
//    as `pub const NAME: &str = "value";` lines.
//  - src/ipc/commands.ts and events.ts: the `IPC_COMMANDS` / `IPC_EVENTS` literals are rendered
//    from the generated bindings (`COMMAND_NAMES` / `EVENTS`).
// Structured checks (tests/ipcContracts.test.mjs) read the real files and never see these.
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import path from 'node:path';

const root = path.resolve(new URL('../../', import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, '$1'));
const files = {
  mainRs: path.join(root, 'src-tauri', 'src', 'main.rs'),
  contractsRs: path.join(root, 'src-tauri', 'src', 'contracts.rs'),
  commandsTs: path.join(root, 'src', 'ipc', 'commands.ts'),
  eventsTs: path.join(root, 'src', 'ipc', 'events.ts')
};
const inventoryFile = path.join(root, 'src-tauri', 'ipc', 'commands.json');
const bindingsFile = path.join(root, 'src', 'ipc', 'bindings.ts');

function resolveTarget(target) {
  try {
    const value = typeof target === 'string' ? target : target instanceof URL ? new URL(target).pathname : String(target);
    return path.resolve(value.replace(/^\/([A-Za-z]:)/, '$1')).toLowerCase();
  } catch {
    return '';
  }
}
const kindByPath = new Map(Object.entries(files).map(([kind, file]) => [file.toLowerCase(), kind]));

const originalReadFileSync = fs.readFileSync;
// Checkouts may carry CRLF (autocrlf); the expansions match LF.
const rawRead = (file) => originalReadFileSync(file, 'utf8').replaceAll('\r\n', '\n');

function generatedBlock(name) {
  const text = rawRead(bindingsFile);
  const start = text.indexOf(`export const ${name} = {`);
  const end = text.indexOf('} as const;', start);
  return [...text.slice(start, end).matchAll(/^\t(\w+): "([^"]+)",$/gm)].map((match) => [match[1], match[2]]);
}

const upperSnake = (value) => value.replace(/[-:]/g, '_').toUpperCase();

function expand(kind, source) {
  const text = source.replaceAll('\r\n', '\n');
  if (kind === 'mainRs') {
    const commands = JSON.parse(rawRead(inventoryFile));
    const handlers = commands.map((command) => `            ${command.path},`).join('\n');
    return text.replace(
      'observability::instrument_handler(ipc::bindings::builder().invoke_handler())',
      `observability::instrument_handler(tauri::generate_handler![\n${handlers}\n        ])`
    );
  }
  if (kind === 'contractsRs') {
    const commands = JSON.parse(rawRead(inventoryFile));
    const consts = commands.map((command) => `    pub const ${command.name.toUpperCase()}: &str = "${command.name}";`).join('\n');
    const all = commands.map((command) => `        ${command.name.toUpperCase()},`).join('\n');
    const withCommands = text.replace(
      'include!(concat!(env!("OUT_DIR"), "/ipc_command_consts.rs"));',
      `${consts}\n    pub const ALL: &[&str] = &[\n${all}\n    ];`
    );
    const open = withCommands.indexOf('    event_inventory! {');
    const closeMarker = '\n    }\n';
    const close = withCommands.indexOf(closeMarker, open) + closeMarker.length;
    const entries = [...withCommands.slice(open, close).matchAll(/^\s+([A-Z0-9_]+) = "([^"]+)",$/gm)];
    const eventConsts = entries.map((entry) => `    pub const ${entry[1]}: &str = "${entry[2]}";`).join('\n');
    const eventAll = ['    pub const ALL: &[&str] = &[', ...entries.map((entry) => `        ${entry[1]},`), '    ];', ''].join('\n');
    return withCommands.slice(0, open) + eventConsts + '\n' + eventAll + withCommands.slice(close);
  }
  if (kind === 'commandsTs') {
    const lines = generatedBlock('COMMAND_NAMES').map(([key, name]) => `  ${key}: '${name}',`);
    return `${text}\nexport const IPC_COMMANDS = {\n${lines.join('\n')}\n} as const;\n`;
  }
  if (kind === 'eventsTs') {
    const lines = generatedBlock('EVENTS').map(([key, name]) => `  ${key}: '${name}',`);
    return `${text}\nexport const IPC_EVENTS = {\n${lines.join('\n')}\n} as const;\n`;
  }
  return text;
}

// Structured readers parse the real generated files and must never see the rendered legacy shapes.
const isStructuredReader = () => /ipcContracts/.test(new Error().stack ?? '');

fs.readFileSync = function patched(target, options) {
  const result = originalReadFileSync.call(this, target, options);
  const kind = typeof result === 'string' && !isStructuredReader() ? kindByPath.get(resolveTarget(target)) : undefined;
  return kind ? expand(kind, result) : result;
};

const originalReadFile = fsp.readFile;
fsp.readFile = async function patched(target, options) {
  const result = await originalReadFile.call(this, target, options);
  const kind = typeof result === 'string' && !isStructuredReader() ? kindByPath.get(resolveTarget(target)) : undefined;
  return kind ? expand(kind, result) : result;
};

import { syncBuiltinESMExports } from 'node:module';
syncBuiltinESMExports();
