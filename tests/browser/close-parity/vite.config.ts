import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  plugins: [svelte()],
  cacheDir: 'node_modules/.vite-close-parity',
  optimizeDeps: { entries: ['tests/browser/close-parity/index.html'] },
  server: { host: '127.0.0.1', port: 5196, strictPort: true, hmr: false }
});
