Search hub (Tier 3 item 3): usage ranking moved to Rust and the renderer modules `searchRanking.ts` and `searchUsage.ts` were deleted.

| Old test (file: title) | Removed | Replacement / reason |
| --- | --- | --- |
| searchRanking.test.mjs | whole file | Module deleted. Usage scoring, caps, hashing and plain-key removal: Rust `search/usage_tier3_tests.rs`, `search/usage_tier3c_tests.rs` |
| searchUxState.test.mjs: ranking accepts injected usage; ranking caches usage map | 2 tests | Module deleted; same Rust usage tests |
| searchStateStorage.test.mjs: usage comes from Rust; usage reader returns a copy | 2 tests | Renderer no longer reads counts. Migration, mirror and panel-size cases are kept |
| searchOverhaulPhase0.test.mjs: `searchRanking.ts` path and legacy-import entries | 2 assertions | The module no longer exists; the remaining import bans still hold |
