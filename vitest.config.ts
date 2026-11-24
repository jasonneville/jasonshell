import { defineConfig } from 'vitest/config';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  plugins: [svelte()],
  resolve: { conditions: ['browser'] },
  test: {
    environment: 'jsdom',
    include: ['tests/components/**/*.test.ts'],
    setupFiles: ['tests/components/setup.ts'],
    restoreMocks: true,
    // Full-suite runs on loaded/shared runners push heavy theme/stack surfaces past the 5s default (TST-14).
    testTimeout: 15000,
    // Informational only (TST-11): `npm run test:coverage`; no thresholds are enforced.
    coverage: {
      provider: 'v8',
      reportOnFailure: true,
      reportsDirectory: 'coverage',
      reporter: ['text-summary', 'json-summary', 'lcov'],
      include: ['src/**/*.{ts,svelte}'],
      exclude: ['src/**/*.d.ts', 'src/ipc/bindings.ts']
    }
  }
});
