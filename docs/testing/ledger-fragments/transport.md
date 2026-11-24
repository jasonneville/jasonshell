# Text-test ledger fragment: lane "transport" (Tier 2 item 6: icon protocol and terminal Channel)

Replacement suites: Rust `src-tauri/src/icon_store/*` (store, LRU, protocol, preview, HICON), `process_manager::icon_cache_tests`,
`stack_popup::terminal_stream` and `stack_popup::terminal` unit tests; renderer `tests/terminalChannelTransport.test.mjs`,
`tests/terminalChannelContract.test.mjs` (structured: JSON inventory, generated capability and bindings), `tests/iconUrl.test.mjs`,
`tests/components/taskbar-group-glyph.test.ts` (img error and stale `data:` fallback), and the terminal component suites driven through
`tests/support/terminalHarness.ts` (Channel frames, replay on attach, CLOSED after final output).

| Old test (file: title) | Removed | Replacement / reason |
|---|---|---|
| backendBlockingLockBoundaries: process manager icon extraction is outside cache mutex guard | whole test | `process_manager::icon_cache_tests` (hit is available while a miss extracts; one extraction per executable) and `icon_store::tests::cache_hit_is_available_while_a_miss_extracts`; the helper it pinned (`BoundedStringCache` users) no longer exists |
| backendBlockingLockBoundaries: bounded icon cache helper enforces ttl and lru-like capacity | whole test | `BoundedStringCache` deleted; `icon_store::lru::tests`, `icon_store::tests::{positive_ttl_*, negative_results_*, source_index_is_count_capped_per_namespace, evicted_blob_*}` |
| stackPopupPagingPhase6Responsiveness: icon cache miss resolves shell icon outside the cache mutex | whole test | `icon_store::tests::{cache_hit_is_available_while_a_miss_extracts, concurrent_misses_for_one_key_share_one_extraction}` |
| stackPopupPagingPhase6Responsiveness: stack/search/process icon caches are bounded by ttl and capacity constants | whole test | per-namespace policy and TTLs are asserted by behaviour in `icon_store::tests` (30 min positive, 20 s window / 30 s other negatives) |
| terminalSequenceRetention.test.mjs (5 tests: lossless tracker, range bridging, exceptional numerics, contiguous intervals, fragmentation) | file deleted | `TerminalSequenceTracker` is gone (the Channel is ordered and exactly-once); ordering, overlap and duplicate handling: `terminalChannelTransport.test.mjs` and `terminal_stream::tests::output_is_exactly_once_and_ordered_across_threads_and_sizes` |
| terminalPollingContract.test.mjs (2 tests: poll command wiring, legacy read shape) | file deleted | commands removed; `terminalChannelContract.test.mjs` asserts attach/ack/detach grants and the absence of poll/read structurally |
| stackBrowserTerminal: stack terminal output chunks require sequenced dedupe identity | whole test | `StackTerminalOutputChunk` removed; frame offsets are the identity (`terminalChannelTransport.test.mjs`) |
| stackBrowserTerminal: terminal reader never blocks on an undrained fallback output queue | whole test | `terminal_stream::tests::a_slow_consumer_bounds_memory_and_gets_a_gap_instead_of_blocking_the_reader` |
| stackBrowserTerminal / stackBrowserPhase1Safety / persistentTerminalPanel: read/poll command asserts | asserts re-pointed | attach/ack/detach take the same `StackCommandAuth::TerminalSessionTarget` guard; authorization is also a Rust test (`terminal_attach_authorizes_the_caller_against_the_session_target`) |
| terminal-retention.test.ts (component, 8 tests: poll adapter, push/poll dedupe, exceptional sequence identity, stale poll settlement) | file deleted | mounted behaviour now covered by terminal-panel-lifecycle/status/tabs through the Channel harness: exactly-once, replay on re-attach, gap marker, CLOSED ordering, no polling timers |
| tests/fixtures/terminalRetention*.mjs (baseline scripts for the tracker and poll adapter) | files deleted | they executed the removed `terminalSequenceTracker.ts` / `pollStackTerminal` sources; the historical measurements stay in docs/evidence |
| systemTray.test.mjs, taskbar/gallery/preview wiring tests | edited, not removed | `iconDataUrl` -> `iconUrl`, `data:` fixtures -> icon-protocol URLs; the tray test now also pins that stale `data:` URLs are dropped |
| terminalChannelTransport / terminal component harness (review round) | tests extended, none removed | owner-token stale detach, ack-after-write, throwing handler, bounded closed memory; the backend mock replays the ring and CLOSED for exited sessions like the real registry |
