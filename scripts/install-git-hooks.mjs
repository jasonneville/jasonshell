// Opt-in hook installer (CI-08): `npm run hooks:install` writes a pre-push hook that runs `npm run validate:fast`.
// Nothing is installed automatically. Remove with `npm run hooks:install -- --uninstall`.
import { chmodSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const MARKER = '# jasonshell-managed pre-push hook';
export const HOOK_BODY = `#!/bin/sh
${MARKER}
# Runs the fast local gate (check, docs, fmt, node + component tests). Skip once with: git push --no-verify
exec npm run validate:fast
`;

export function gitHooksDir(cwd) {
  const result = spawnSync('git', ['rev-parse', '--git-path', 'hooks'], { cwd, encoding: 'utf8' });
  if (result.status !== 0) throw new Error(`git rev-parse failed: ${result.stderr}`);
  return resolve(cwd, result.stdout.trim());
}

export function installHook(hooksDir, { uninstall = false } = {}) {
  const file = join(hooksDir, 'pre-push');
  const existing = existsSync(file) ? readFileSync(file, 'utf8') : null;
  if (existing !== null && !existing.includes(MARKER)) {
    throw new Error(`Refusing to overwrite an existing unmanaged pre-push hook: ${file}`);
  }
  if (uninstall) {
    if (existing !== null) rmSync(file);
    return 'removed';
  }
  mkdirSync(hooksDir, { recursive: true });
  writeFileSync(file, HOOK_BODY.replace(/\r\n/g, '\n'));
  try { chmodSync(file, 0o755); } catch { /* Windows */ }
  return 'installed';
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  try {
    const cwd = fileURLToPath(new URL('../', import.meta.url));
    const hooksDir = gitHooksDir(cwd);
    if (!resolve(hooksDir).startsWith(resolve(cwd))) console.warn(`NOTICE: hooks directory ${hooksDir} is outside this checkout (core.hooksPath or a shared git dir); the hook will apply to every checkout sharing it.`);
    console.log(`pre-push hook ${installHook(hooksDir, { uninstall: process.argv.includes('--uninstall') })}`);
  } catch (error) {
    console.error(String(error.message));
    process.exitCode = 1;
  }
}
