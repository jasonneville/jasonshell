import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const DUMP_SCRIPT = fileURLToPath(new URL('./ps-ast-dump.ps1', import.meta.url));

export const canParsePowerShell = process.platform === 'win32';

/**
 * Parser-only structural dump (PowerShell AST, never executed) of the script at `file`, as parsed JSON:
 * { errors, params, functions, commands, binary, strings, ifs, assignments, exits, throws }.
 * Windows PowerShell 5.1 ships with Windows; callers skip elsewhere (see `canParsePowerShell`).
 */
export function dumpPowerShellFile(file) {
  const result = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', DUMP_SCRIPT, '-Path', file], {
    encoding: 'utf8',
    maxBuffer: 32 * 1024 * 1024
  });
  if (result.status !== 0) throw new Error(`PowerShell AST dump failed (${result.status}): ${result.stderr || result.stdout}`);
  return JSON.parse(result.stdout);
}

/** Commands whose extent lies within [start, end] (inclusive source lines). */
export function within(items, start, end) {
  return items.filter((item) => item.line >= start && item.endLine <= end);
}
