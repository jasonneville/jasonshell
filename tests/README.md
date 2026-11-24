# tests/

Executable tests only (evidence and handoff notes live in `docs/evidence/`). The strategy, lanes and the source-text
policy are in [`docs/testing/README.md`](../docs/testing/README.md).

| Path | Lane |
|---|---|
| `*.test.mjs` | Node contract tests (`npm run test:node`); classification in `docs/testing/text-test-ledger.md` |
| `components/` | vitest + jsdom component tests (`npm run test:component`) |
| `browser/specs/` | Playwright browser specs (`npm run test:browser`); fixtures in `browser/<name>/` |
| `runtime-ram/` | mounted-component RAM acceptance (`npm run test:ram`) |
| `support/` | shared helpers: `repoSource`, `sourceExtract`, `rustSource`, `cssRules`, `mockIpc.ts`, `textAssertionAnalysis` |
| `fixtures/` | JSON/TS fixtures |
| `native/` | Rust sources compiled by the native tests |
