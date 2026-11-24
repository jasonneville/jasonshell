# Tier 2 performance baseline (2026-11-23)

Audit refs: RS-51 (no observability), RS-52 (no benchmarks), BLD-09.

## How this was measured

- Command: `npm run perf:baseline` (`scripts/perf-baseline.mjs`): `cargo test --profile perf --bin jason-shell perf_baseline -- --ignored --nocapture --test-threads=1`.
- Profile `perf` = `release` (opt-level 3) with `lto = false`, `codegen-units = 16`, `strip = "none"`. It is built into `src-tauri/target/perf` (`CARGO_TARGET_DIR`), so `src-tauri/target/release/jason-shell.exe` is never rebuilt or overwritten. The release exe's modification time was checked before and after the run and did not change.
- Machine: AMD Ryzen 7 5800X3D (8 cores / 16 threads), 31.9 GB RAM, Windows 10 Home 10.0.19045, `rustc 1.97.1`. One warm-up run, then N timed runs; `min` / `median` / `p95` are wall-clock per run. Single machine, single session, no isolation from other processes (another `cargo test` run was active on the same machine during part of this session, so `p95` values in particular may include contention noise). Treat numbers as order-of-magnitude baselines, not a CI gate (the tests assert only sanity, never timing).
- Source: `src-tauri/src/stack_popup/perf_baseline.rs` (7 `#[ignore]`d tests, all passed).

## Results

| Hot path | Input | Runs | min | median | p95 |
|---|---|---|---|---|---|
| Folder page, offset 0 (read + sort + session, page of 200) | 10,000 entries (9,500 files, 500 dirs) in a temp dir, warm FS cache | 7 | 18.8 ms | 21.0 ms | 26.2 ms |
| `parse_git_status_paths` (porcelain `-z` parse to path set) | 1.0 MB, 18,868 entries | 15 | 22.9 ms | 30.3 ms | 44.4 ms |
| `stack_git_status_from_porcelain` (full status model) | same 1.0 MB | 15 | 23.7 ms | 25.3 ms | 32.7 ms |
| `rank_visible_results("project notes", ..)` | 2,000 rows (apps/files/folders), limit 20 | 25 | 28.5 ms | 31.0 ms | 34.9 ms |
| (of which `Vec<SearchResult>::clone` only) | same 2,000 rows | 25 | 0.96 ms | 1.33 ms | 1.68 ms |
| `decode_terminal_output_chunk` | 860,000 bytes mixed ASCII/multi-byte in 4,093-byte reads | 15 | 0.48 ms | 0.50 ms | 0.60 ms |
| PNG encode 16x16 RGBA | synthetic icon | 200 | 2 us | 2 us | 8 us |
| PNG encode 32x32 RGBA | synthetic icon | 200 | 6 us | 7 us | 19 us |
| PNG encode 48x48 RGBA | synthetic icon | 200 | 11 us | 11 us | 22 us |
| PNG encode 64x64 RGBA | synthetic icon | 200 | 17 us | 17 us | 19 us |
| base64 data-URL build 32x32 / 64x64 | from encoded PNG | 200 | 1 us / 4 us | 1 us / 4 us | 2 us / 4 us |
| `BoundedStringCache` insert, 512 keys, capacity 256 (each ~2 KB value) | 512 inserts per run | 50 | 0.60 ms | 0.68 ms | 1.28 ms |
| `BoundedStringCache` get, same cache | 512 lookups per run | 50 | 4.85 ms | 5.02 ms | 7.51 ms |

Observations (not yet acted on):

- Search ranking at ~31 ms for 2,000 rows is the heaviest pure CPU path measured; only ~1.3 ms of it is cloning the input. Real searches rank at most a few hundred rows, so a keystroke is unlikely to pay this in full, but it bounds the worst case.
- `BoundedStringCache::get_cloned` costs ~10 us per lookup at capacity 256 versus ~1.3 us per insert: `get_cloned` runs `evict_expired` and an O(n) `order.retain` LRU touch on every hit. It is invisible at today's call rates but scales with capacity.
- Git porcelain parsing is ~25-30 ms per MB, i.e. a 100k-file dirty tree (~5 MB) costs ~150 ms on a worker thread. The 8 MiB stdout cap bounds it.
- Terminal decode is cheap (~1.7 GB/s equivalent); the emit and IPC costs dominate terminal output, not decoding.
- PNG encode and base64 are negligible CPU. The cost of icons is bytes on the wire.

## Serialized payload sizes (current base64 data-URL form)

Synthetic 32x32 RGBA icons (shaded disc with noise, 4,096 raw bytes, 1,980-byte PNG, 2,662-byte `data:image/png;base64,` URL). Real shell icons will differ in compressibility; the structure (one full data URL per row, repeated for repeated executables) is what is representative.

| Payload | Shape | JSON bytes | Icon bytes inside | Icon share | Serialize median |
|---|---|---|---|---|---|
| Process list (`list_processes`) | 300 rows, 40 distinct icons, one copy per row | 990,103 | 801,872 | 81.0% | 1.07 ms |
| same, icons removed | 300 rows | 188,831 | 0 | 0% | n/a |
| Taskbar snapshot (broadcast event) | 30 windows, one icon each | 87,288 | 80,168 | 91.8% | 60 us |

Base64 adds ~34% over raw PNG bytes at every measured size (16: 36.8%, 32: 34.4%, 48: 33.9%, 64: 33.7%). Icons are 81-92% of both payloads, so deduplicating icons by executable/path key (send each distinct icon once, reference by key) is the dominant lever: for the process list, 300 rows to 40 distinct icons would cut roughly 0.8 MB to ~0.1 MB. This is a measurement only; no payload shape was changed.

## Memory snapshot of the running shell tree

Not captured. When this was attempted (read-only `Get-CimInstance Win32_Process`, 2026-11-23 14:26 local), no `jason-shell.exe` process (and no `msedgewebview2.exe`) was running on the machine, so there was no shell tree to sample. No process was touched. The new `export_diagnostics` `performance.process` section reports the shell process's own working set / peak working set / pagefile usage once a build containing the observability module is running; WebView2 child processes are not included there and still need an external snapshot (`Get-CimInstance Win32_Process` filtered to `jason-shell.exe` descendants).

## What is measured vs. not

Measured here: pure, in-process hot-path CPU cost and serialized sizes on synthetic but realistic inputs, in an optimized non-LTO build.

Not measured:

- UI-thread stalls and per-command main-thread dispatch times in live use. That data only exists once a build with `observability` is running: `JASONSHELL_LOG=debug` logs per-command dispatch, `warn`/`error` log slow dispatches (over 50 ms) and UI probe latency (over 100 ms / 1 s), and `export_diagnostics` returns the aggregated `performance` section.
- Real shell icon extraction, COM, Explorer taskbar scanning, WebView2 render cost, or IPC transport time (only serialization was timed).
- Cold-cache folder listing, network drives, antivirus effects, or thin-LTO release codegen (the `perf` profile is optimized but not LTO, so absolute numbers may be slightly pessimistic versus the shipped release build).
- Idle cost of the stall probe itself (one thread parked on a 500 ms channel timeout plus one posted closure per tick) was reasoned about, not benchmarked.

## After item 6 (icon protocol and terminal Channel)

Measured with the same command, profile and machine as above (`npm run perf:baseline`, 8 `#[ignore]`d tests, all passed), after the `icon_store` module (one process-wide icon store plus the `icon://` protocol) and the per-session terminal Channel replaced the four `BoundedStringCache` users, the base64 data URLs and the event-plus-poll terminal path. `BoundedStringCache` and `decode_terminal_output_chunk` no longer exist, so their rows have no "after"; the replacements are measured instead. The `data_url` rows below are the unchanged pre-change payload shape (same synthetic inputs) re-measured in the same run, so before and after share one noise level.

### Icon cache

| Operation (512 keys, ~1.5 KB PNG each) | Before (`BoundedStringCache`, capacity 256) | After (`IconStore`, process namespace) |
|---|---|---|
| insert per run | 0.68 ms median (1.3 us per key) | 0.99 ms median (1.9 us per key: includes the SHA-256 of the PNG and the blob insert) |
| get per run | 5.02 ms median (9.8 us per key, O(n) per hit) | 0.067 ms median (0.13 us per key) |
| get, 4,000-key working set | n/a (capacity 128-256 thrashed) | 0.47 ms per 4,000 lookups (0.12 us per key, still O(1)) |
| insert, 4,000 keys (stack namespace, capacity 2,048) | n/a | 7.95 ms per 4,000 (2.0 us per key) |

Hits are about 75x cheaper at the old working-set size and do not clone any PNG or string bytes (an `Arc<str>` URL is shared). Inserts cost slightly more because content hashing is now part of an insert; inserts only happen on a cache miss, which also pays the shell extraction (orders of magnitude more).

### Payload sizes (300-row process list, 30-window taskbar snapshot)

| Payload | Shape | JSON bytes before (data URL per row) | JSON bytes after (icon URL per row) | Change | Serialize median before / after |
|---|---|---|---|---|---|
| Process list | 300 rows, 40 distinct icons | 988,903 | 203,231 | -79.4% (icons: 801,872 B -> 16,200 B) | 874 us / 247 us |
| Taskbar snapshot | 30 windows, one icon each | 87,168 | 8,620 | -90.1% (icons: 80,168 B -> 1,620 B) | 59 us / 11 us |

Each icon string is now 54 bytes (`http://icon.localhost/` plus 32 hex) instead of 2,674. The webview fetches each distinct PNG once through the protocol (immutable cache headers) instead of parsing and re-decoding a data URL per row per second; the 40 distinct icons cost about 40 x 2 KB once, not 300 x 2.7 KB per tick. The per-tick process-list payload is now dominated by the row metadata (187,631 B without icons).

### Terminal output (860,080 bytes of ANSI-coloured mixed ASCII/multi-byte output)

| Path | Messages | Bytes crossing IPC | Notes |
|---|---|---|---|
| Before (reconstructed): one JSON event per 4 KiB read | 210 events | 1,076,302 (JSON strings, `\u001b` escaped, +25%) | each event was a script evaluation in the webview; plus a second copy in a 1,024-slot poll queue; plus a 1 s poll per runtime and a 1.5 s watchdog per pane |
| After: 4 KiB PTY reads into the stream, coalesced | 14 frames | 860,206 (raw bytes + 9-byte headers) | 26.9 ms to deliver with an acknowledging consumer |
| After: 64 KiB PTY reads (what the reader does now) | 14 frames | 860,206 | 14.8 ms to deliver; the producer side alone (`push`) takes 34 us per 860 KB |

That is 15x fewer messages, 20% fewer bytes, no UTF-8 decode, no JSON and no polling in steady state (the exit watcher blocks on the process handle). The first byte after an idle period is flushed immediately (asserted by `first_byte_after_idle_flushes_immediately_without_waiting_for_the_window`), so typing echo does not wait for the 12 ms coalescing window.

Not measured: webview-side cost (decode of the ArrayBuffer path versus script evaluation), live ConPTY throughput, and real shell icons; these need a running shell and were not run (no live launch by rule).
