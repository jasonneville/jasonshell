import { defineConfig, type Plugin } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

// The fixture serves the production surface under the SAME Content-Security-Policy as the packaged app (tauri.conf.json
// app.security.csp), injected as a <meta>, so a new network path (a map tile host, a worker from a blob: URL, ...) that the
// real policy forbids fails here instead of only in the native shell. Vite dev needs one extra: `ws:` for HMR.
const conf = JSON.parse(readFileSync(fileURLToPath(new URL('../../../src-tauri/tauri.conf.json', import.meta.url)), 'utf8'));
const csp = String(conf.app.security.csp).replace(/connect-src([^;]*)/, (_all, sources) => `connect-src${sources} ws:`);

const cspMeta = (): Plugin => ({
  name: 'island-fixture-csp',
  transformIndexHtml: () => [{ tag: 'meta', attrs: { 'http-equiv': 'Content-Security-Policy', content: csp }, injectTo: 'head-prepend' }],
});

export default defineConfig({
  root: fileURLToPath(new URL('.', import.meta.url)),
  plugins: [cspMeta(), svelte()],
  server: { fs: { allow: [fileURLToPath(new URL('../../../', import.meta.url))] } },
});
