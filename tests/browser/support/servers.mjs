// Fixture dev-server pool shared by every browser spec. Each fixture keeps its own vite.config.ts because the
// fixtures alias @tauri-apps/api to fixture-specific bridges, so one server cannot serve all of them; the pool
// starts them lazily on port 0 (no fixed-port collisions), caches them, and closes them together.
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createServer, loadConfigFromFile } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { REPO_ROOT } from './browser.mjs';

const FIXTURES_DIR = join(REPO_ROOT, 'tests', 'browser');
const servers = new Map();
// Specs run in parallel processes: each process gets its own dependency-optimizer cache so concurrent servers for the
// same fixture never race on one cacheDir (that raced into mid-run "optimized dependencies changed" reloads).
const cacheRoot = mkdtempSync(join(tmpdir(), 'jasonshell-vite-cache-'));

export function fixturePath(name) {
  return join(FIXTURES_DIR, name);
}

/** Starts (or reuses) the dev server for `name`. Returns { origin, base } where base is the fixture's URL prefix. */
export async function fixtureServer(name) {
  if (!servers.has(name)) servers.set(name, startServer(name));
  return servers.get(name);
}

async function startServer(name) {
  const directory = fixturePath(name);
  const configFile = join(directory, 'vite.config.ts');
  const inline = {
    logLevel: 'error',
    cacheDir: join(cacheRoot, name),
    // The repo root holds multi-GB build output; never crawl it (the watcher otherwise spins for minutes).
    server: { host: '127.0.0.1', port: 0, strictPort: false, hmr: false, watch: { ignored: ['**/src-tauri/target/**', '**/target/**', '**/node_modules/**', '**/.git/**', '**/test-results/**', '**/dist*/**', '**/.local/**'] } },
  };
  let server;
  if (existsSync(configFile)) {
    // Configs without an explicit root (close-parity, ui-audit-panels) are served from the repository root.
    const loaded = await loadConfigFromFile({ command: 'serve', mode: 'development' }, configFile);
    server = await createServer({ configFile, ...inline, ...(loaded?.config.root ? {} : { root: REPO_ROOT }) });
  } else {
    server = await createServer({ configFile: false, root: REPO_ROOT, plugins: [svelte()], optimizeDeps: { entries: [`tests/browser/${name}/index.html`] }, ...inline, server: { ...inline.server, fs: { allow: [REPO_ROOT] } } });
  }
  await server.listen();
  const origin = `http://127.0.0.1:${server.httpServer.address().port}`;
  const servesFromRepoRoot = server.config.root.replaceAll('\\', '/').replace(/\/$/, '') === REPO_ROOT.replaceAll('\\', '/').replace(/\/$/, '');
  return { server, origin, base: servesFromRepoRoot ? `${origin}/tests/browser/${name}/` : `${origin}/` };
}

export async function closeFixtureServers() {
  const pending = [...servers.values()];
  servers.clear();
  await Promise.allSettled(pending.map(async (started) => (await started).server.close()));
  rmSync(cacheRoot, { recursive: true, force: true });
}
