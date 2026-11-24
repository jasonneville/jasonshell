import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { fileURLToPath } from 'node:url';
const directory = fileURLToPath(new URL('.', import.meta.url));
const bridge = fileURLToPath(new URL('./bridge.ts', import.meta.url));
export default defineConfig({
  root: directory, plugins: [svelte()],
  resolve: { alias: Object.fromEntries(['core', 'event', 'window', 'webviewWindow'].map((name) => [`@tauri-apps/api/${name}`, bridge])) },
  server: { host: '127.0.0.1', port: 4186, strictPort: true, fs: { allow: [fileURLToPath(new URL('../../../', import.meta.url))] } },
  build: { outDir: fileURLToPath(new URL('../../../node_modules/.cache/stack-open-with-browser', import.meta.url)), emptyOutDir: true }
});
