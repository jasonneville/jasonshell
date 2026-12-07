//! Release-mode timing baselines for pure hot paths (audit RS-52).
//!
//! Every test is `#[ignore]`: run them with `npm run perf:baseline`, which builds
//! in a separate target directory with optimizations and prints one `PERF` line
//! per measurement. They assert only sanity (non-empty output), never timing,
//! so they cannot flake; the numbers are the product.

use crate::icon_store::{IconSource, IconStore, Lookup};
use crate::process_manager::ProcessInfo;
use crate::search::contracts::{
    SearchProviderId, SearchResult, SearchResultAction, SearchResultKind,
};
use crate::task_windows::{TaskbarWindow, TaskbarWindowActivityState, TaskbarWindowAttentionState};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use std::collections::HashMap;
use std::hint::black_box;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const IGNORE: &str = "release-mode timing baseline; run via `npm run perf:baseline`";

struct Stats {
    min: Duration,
    median: Duration,
    p95: Duration,
    runs: usize,
}

/// One warm-up run, then `runs` timed runs.
fn measure(name: &str, runs: usize, mut work: impl FnMut()) -> Stats {
    work();
    let mut samples: Vec<Duration> = (0..runs)
        .map(|_| {
            let started = Instant::now();
            work();
            started.elapsed()
        })
        .collect();
    samples.sort();
    let stats = Stats {
        min: samples[0],
        median: samples[samples.len() / 2],
        p95: samples[((samples.len() * 95).div_ceil(100)).clamp(1, samples.len()) - 1],
        runs,
    };
    println!(
        "PERF {name} runs={} min_us={} median_us={} p95_us={}",
        stats.runs,
        stats.min.as_micros(),
        stats.median.as_micros(),
        stats.p95.as_micros()
    );
    stats
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "jasonshell-perf-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_nanos())
        ));
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Deterministic pseudo-random bytes (no rand dependency).
fn lcg(seed: &mut u64) -> u64 {
    *seed = seed
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *seed >> 33
}

/// A synthetic icon: a shaded disc with mild noise, RGBA 8-bit.
fn synthetic_icon_rgba(size: u32, seed: u64) -> Vec<u8> {
    let mut state = seed;
    let center = size as f32 / 2.0;
    let mut pixels = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let distance =
                (((x as f32 - center).powi(2) + (y as f32 - center).powi(2)).sqrt()) / center;
            let noise = (lcg(&mut state) % 9) as f32;
            if distance <= 0.92 {
                let shade = 60.0 + 150.0 * (1.0 - distance);
                pixels.extend_from_slice(&[
                    (shade + noise).min(255.0) as u8,
                    (shade * 0.7 + noise).min(255.0) as u8,
                    (180.0 - shade * 0.4 + noise).clamp(0.0, 255.0) as u8,
                    255,
                ]);
            } else {
                pixels.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    pixels
}

fn encode_png(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("png header");
    writer.write_image_data(pixels).expect("png data");
    drop(writer);
    output
}

fn data_url(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", BASE64.encode(png))
}

#[test]
#[ignore = "release-mode timing baseline; run via `npm run perf:baseline`"]
fn perf_folder_listing_10k_entries() {
    let _ = IGNORE;
    let dir = TempDir::new("folder10k");
    for index in 0..9_500 {
        std::fs::write(dir.0.join(format!("file_{index:05}.txt")), b"x").expect("write file");
    }
    for index in 0..500 {
        std::fs::create_dir(dir.0.join(format!("dir_{index:04}"))).expect("create dir");
    }
    let path = dir.0.to_string_lossy().into_owned();
    let mut total = 0;
    measure("folder_page_offset0_10k_entries", 7, || {
        let page = super::paging::read_stack_folder_page_with_session(&path, None, 0, 200)
            .expect("folder page");
        total = page.total;
        black_box(&page);
    });
    assert_eq!(total, 10_000);
}

#[test]
#[ignore = "release-mode timing baseline; run via `npm run perf:baseline`"]
fn perf_porcelain_status_parse_1mb() {
    let mut porcelain = Vec::new();
    let mut seed = 7_u64;
    let mut index = 0_u64;
    while porcelain.len() < 1_000_000 {
        let status = match lcg(&mut seed) % 4 {
            0 => " M",
            1 => "M ",
            2 => "??",
            _ => "A ",
        };
        porcelain.extend_from_slice(
            format!(
                "{status} src/module_{:03}/component_{index:06}/file_name_{:04}.rs\0",
                index % 400,
                lcg(&mut seed) % 10_000
            )
            .as_bytes(),
        );
        index += 1;
    }
    println!(
        "PERF porcelain_input entries={index} bytes={}",
        porcelain.len()
    );
    let root = std::path::Path::new(r"C:\repo");
    let mut paths = 0;
    measure("git_status_paths_parse_1mb", 15, || {
        paths = super::git_status::parse_git_status_paths(root, black_box(&porcelain)).len();
    });
    assert!(paths > 0);
    let empty: HashMap<String, (usize, usize)> = HashMap::new();
    let mut entries = 0;
    measure("git_status_full_from_porcelain_1mb", 15, || {
        let status = super::git_status::stack_git_status_from_porcelain(
            root,
            "main".to_string(),
            None,
            (None, None),
            black_box(&porcelain),
            &empty,
            &empty,
            &empty,
        );
        entries = status.entries.len();
    });
    assert!(entries > 0);
}

fn search_row(index: usize) -> SearchResult {
    let (provider_id, kind, action) = match index % 3 {
        0 => (
            SearchProviderId::Apps,
            SearchResultKind::App,
            SearchResultAction::OpenApp {
                path: format!(r"C:\Program Files\App{index}\app{index}.exe"),
            },
        ),
        1 => (
            SearchProviderId::Everything,
            SearchResultKind::File,
            SearchResultAction::OpenFile {
                path: format!(r"C:\Users\me\Documents\project_{index}\notes_{index}.txt"),
            },
        ),
        _ => (
            SearchProviderId::LocalFolders,
            SearchResultKind::Folder,
            SearchResultAction::OpenFolder {
                path: format!(r"C:\Users\me\Projects\project_{index}"),
            },
        ),
    };
    SearchResult {
        id: format!("row-{index}"),
        provider_id,
        kind,
        title: format!("Project item {index} notes"),
        subtitle: Some(format!(r"C:\Users\me\Projects\project_{index}")),
        path: Some(format!(r"C:\Users\me\Projects\project_{index}")),
        action,
        terms: vec![format!("project{index}")],
        aliases: Vec::new(),
        score: (index % 100) as i32,
        provider_signal: 0,
        match_reason: String::new(),
        record_key: format!("key-{index}"),
        title_highlight_data: Vec::new(),
        subtitle_highlight_data: Vec::new(),
        icon_url: None,
        reserve: false,
    }
}

#[test]
#[ignore = "release-mode timing baseline; run via `npm run perf:baseline`"]
fn perf_search_scoring_2k_entries() {
    let rows: Vec<SearchResult> = (0..2_000).map(search_row).collect();
    let mut kept = 0;
    measure("search_rank_visible_results_2k_rows", 25, || {
        kept =
            crate::search::scoring::rank_visible_results("project notes", rows.clone(), 20).len();
    });
    assert!(kept > 0);
    measure("search_rows_clone_only_2k_rows", 25, || {
        black_box(rows.clone());
    });
}

/// ~860 KB of mixed ASCII, ANSI colour and multi-byte output (the baseline's terminal workload).
fn terminal_workload() -> Vec<u8> {
    "\x1b[32mbuild step ok\x1b[0m \u{2713} \u{65e5}\u{672c}\u{8a9e} progress 100%\r\n"
        .repeat(16_540)
        .into_bytes()
}

/// Feeds `workload` to a stream in `read_size` pieces (what the PTY reader does), with an ack-ing
/// consumer, and returns (messages, wire bytes, elapsed).
fn run_terminal_stream(workload: &[u8], read_size: usize) -> (u64, u64, Duration) {
    use super::terminal_stream::{test_support::VecSink, TerminalStream};
    let stream = TerminalStream::new(2 * 1024 * 1024);
    let sink = VecSink::new();
    let flusher = stream.spawn_flusher().expect("flusher thread");
    stream.attach(0, sink.clone()).expect("attach");
    let started = Instant::now();
    for chunk in workload.chunks(read_size) {
        stream.push(chunk);
        stream.ack(stream.total());
    }
    // Deliver the tail: keep acking until everything the ring still holds was sent.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        stream.ack(stream.total());
        let delivered = sink.frames().last().is_some_and(|frame| {
            matches!(
                super::terminal_stream::test_support::decode(frame),
                super::terminal_stream::test_support::Decoded::Output(offset, ref data)
                    if offset + data.len() as u64 == workload.len() as u64
            )
        });
        if delivered || Instant::now() > deadline {
            break;
        }
        std::thread::sleep(Duration::from_micros(200));
    }
    let elapsed = started.elapsed();
    let messages = sink.frames().len() as u64;
    let wire: u64 = sink.frames().iter().map(|frame| frame.len() as u64).sum();
    stream.shutdown();
    flusher.join().expect("flusher");
    (messages, wire, elapsed)
}

#[test]
#[ignore = "release-mode timing baseline; run via `npm run perf:baseline`"]
fn perf_terminal_stream_throughput() {
    let workload = terminal_workload();
    println!("PERF terminal_workload bytes={}", workload.len());
    // Before (reconstructed): one JSON event per 4 KiB read, text decoded and JSON-escaped.
    let text = String::from_utf8_lossy(&workload).into_owned();
    let mut events = 0_u64;
    let mut json_bytes = 0_u64;
    let started = Instant::now();
    let mut boundary = 0;
    while boundary < text.len() {
        let mut end = (boundary + 4096).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let payload = serde_json::json!({
            "sessionId": "stack-term-1700000000000-1",
            "stream": "stdout",
            "text": &text[boundary..end],
            "sequence": events + 1,
        });
        json_bytes += serde_json::to_vec(&payload).expect("serialize").len() as u64;
        events += 1;
        boundary = end;
    }
    println!(
        "PERF terminal_before_emit_per_4k_read events={events} json_bytes={json_bytes} encode_ms={:.2}",
        started.elapsed().as_secs_f64() * 1000.0
    );
    for (label, read_size) in [("4k_reads", 4096), ("64k_reads", 64 * 1024)] {
        let (messages, wire, elapsed) = run_terminal_stream(&workload, read_size);
        println!(
            "PERF terminal_after_stream_{label} messages={messages} wire_bytes={wire} elapsed_ms={:.2}",
            elapsed.as_secs_f64() * 1000.0
        );
        assert!(messages > 0 && wire >= workload.len() as u64 / 2);
    }
    // The reader's real cadence is large reads; measure the producer side cost alone.
    measure("terminal_stream_push_860kb_in_64k_reads", 15, || {
        let stream =
            super::terminal_stream::TerminalStream::new(super::terminal_stream::REPLAY_RING_BYTES);
        for chunk in workload.chunks(64 * 1024) {
            stream.push(black_box(chunk));
        }
        black_box(stream.total());
    });
}

#[test]
#[ignore = "release-mode timing baseline; run via `npm run perf:baseline`"]
fn perf_png_encode_and_data_url() {
    for size in [16_u32, 32, 48, 64] {
        let pixels = synthetic_icon_rgba(size, 11);
        let mut png_len = 0;
        measure(&format!("png_encode_{size}x{size}_rgba"), 200, || {
            png_len = encode_png(size, size, black_box(&pixels)).len();
        });
        let png = encode_png(size, size, &pixels);
        let url = data_url(&png);
        println!(
            "PERF png_size size={size} raw_rgba_bytes={} png_bytes={png_len} data_url_bytes={} base64_overhead_pct={:.1}",
            pixels.len(),
            url.len(),
            (url.len() as f64 - png.len() as f64) / png.len() as f64 * 100.0
        );
        measure(&format!("png_base64_data_url_{size}x{size}"), 200, || {
            black_box(data_url(black_box(&png)));
        });
    }
}

#[test]
#[ignore = "release-mode timing baseline; run via `npm run perf:baseline`"]
fn perf_icon_store() {
    // Same shape as the old BoundedStringCache measurement (512 keys, ~2 KB values) so the
    // numbers compare directly: insert = intern the PNG + record the source key; get = hit.
    let store = IconStore::new(32 * 1024 * 1024);
    let pngs: Vec<Vec<u8>> = (0..512_u16)
        .map(|index| {
            let mut png = vec![(index % 251) as u8; 1_500];
            png[0] = 0x89;
            png[1] = (index >> 1) as u8;
            png[2] = (index & 0xff) as u8;
            png
        })
        .collect();
    let keys: Vec<String> = (0..512)
        .map(|index| format!(r"c:\path\item_{index}.exe"))
        .collect();
    measure("icon_store_insert_512_keys", 50, || {
        for (key, png) in keys.iter().zip(&pngs) {
            store.store(IconSource::Process, key.clone(), Some(png.clone()));
        }
    });
    let mut hits = 0;
    measure("icon_store_get_512_keys", 50, || {
        hits = 0;
        for key in &keys {
            if let Lookup::Hit(Some(icon)) = store.lookup(IconSource::Process, key) {
                black_box(icon.url());
                hits += 1;
            }
        }
    });
    assert_eq!(hits, 512, "capacity holds the whole working set");
    // Old cache capacity was 128-256; a 4096-key working set now stays O(1) per operation.
    let big_keys: Vec<String> = (0..4_000)
        .map(|index| format!(r"c:\big\item_{index}.exe"))
        .collect();
    measure("icon_store_insert_4000_keys", 20, || {
        for (index, key) in big_keys.iter().enumerate() {
            store.store(
                IconSource::Stack,
                key.clone(),
                Some(pngs[index % pngs.len()].clone()),
            );
        }
    });
    measure("icon_store_get_4000_keys", 20, || {
        for key in &big_keys {
            black_box(store.lookup(IconSource::Stack, key));
        }
    });
}

#[test]
#[ignore = "release-mode timing baseline; run via `npm run perf:baseline`"]
fn perf_payload_sizes_current_base64_form() {
    // 32x32 icons: the common shell-icon size. Process rows reuse a modest set of
    // distinct icons (one per executable), but the payload carries one copy per row.
    let distinct_icons: Vec<String> = (0..40)
        .map(|seed| data_url(&encode_png(32, 32, &synthetic_icon_rgba(32, seed))))
        .collect();
    payload_sizes("data_url", &distinct_icons);
}

#[test]
#[ignore = "release-mode timing baseline; run via `npm run perf:baseline`"]
fn perf_payload_sizes_icon_url_form() {
    // The same 40 icons, stored once in the icon store; rows carry `http://icon.localhost/<hash>`.
    let store = IconStore::new(32 * 1024 * 1024);
    let distinct_icons: Vec<String> = (0..40)
        .map(|seed| {
            store
                .intern_png(encode_png(32, 32, &synthetic_icon_rgba(32, seed)))
                .expect("icon stored")
                .url_string()
        })
        .collect();
    payload_sizes("icon_url", &distinct_icons);
}

fn payload_sizes(form: &str, distinct_icons: &[String]) {
    let icon_bytes = distinct_icons[0].len();
    println!("PERF payload_icon form={form} icon_string_bytes_each~={icon_bytes}");

    let processes: Vec<ProcessInfo> = (0..300_u32)
        .map(|index| ProcessInfo {
            pid: 1_000 + index,
            parent_pid: Some(4),
            parent_name: Some("services.exe".to_string()),
            name: format!("process_{index}.exe"),
            icon_url: Some(distinct_icons[index as usize % distinct_icons.len()].clone()),
            executable_path: Some(format!(r"C:\Program Files\Vendor\App{index}\process_{index}.exe")),
            command_line: Some(format!(
                r#""C:\Program Files\Vendor\App{index}\process_{index}.exe" --flag --profile=default"#
            )),
            listening_ports: vec![],
            cpu_percent: Some(1.5),
            memory_bytes: Some(120_000_000),
            memory_percent: Some(0.7),
            gpu_percent: None,
            thread_count: Some(24),
            start_time_ms: Some(1_700_000_000_000),
            creation_time_100ns: Some("133500000000000000".to_string()),
            normalized_image_path: Some(format!(
                r"c:\program files\vendor\app{index}\process_{index}.exe"
            )),
            child_process_count: 0,
            descendant_process_count: 0,
            workspace_hint: None,
            status: "running".to_string(),
            is_killable: true,
        })
        .collect();
    let with_icons = serde_json::to_vec(&processes)
        .expect("serialize processes")
        .len();
    let icon_share: usize = processes
        .iter()
        .map(|process| process.icon_url.as_ref().map_or(0, String::len))
        .sum();
    let mut without_icons = processes.clone();
    for process in &mut without_icons {
        process.icon_url = None;
    }
    let without = serde_json::to_vec(&without_icons).expect("serialize").len();
    println!(
        "PERF payload_process_list form={form} rows=300 json_bytes_with_icons={with_icons} json_bytes_without_icons={without} icon_bytes={icon_share} icon_share_pct={:.1}",
        icon_share as f64 / with_icons as f64 * 100.0
    );
    measure(
        &format!("serialize_process_list_300_rows_{form}"),
        50,
        || {
            black_box(serde_json::to_vec(black_box(&processes)).expect("serialize"));
        },
    );

    let windows: Vec<TaskbarWindow> = (0..30_u32)
        .map(|index| TaskbarWindow {
            hwnd: format!("{}", 0x10_0000 + index),
            title: format!("Document {index} - Some Application"),
            process_id: 2_000 + index,
            process_name: format!("app_{index}"),
            icon_url: distinct_icons[index as usize % distinct_icons.len()].clone(),
            is_active: index == 0,
            is_minimized: false,
            activity_state: TaskbarWindowActivityState::Idle,
            notification_count: 0,
            attention_state: TaskbarWindowAttentionState::Idle,
            toast_count: 0,
            on_current_desktop: true,
            desktop_index: None,
            monitor_key: String::new(),
        })
        .collect();
    let with_icons = serde_json::to_vec(&windows)
        .expect("serialize windows")
        .len();
    let icon_share: usize = windows.iter().map(|window| window.icon_url.len()).sum();
    println!(
        "PERF payload_taskbar_snapshot form={form} windows=30 json_bytes_with_icons={with_icons} icon_bytes={icon_share} icon_share_pct={:.1}",
        icon_share as f64 / with_icons as f64 * 100.0
    );
    measure(
        &format!("serialize_taskbar_snapshot_30_windows_{form}"),
        200,
        || {
            black_box(serde_json::to_vec(black_box(&windows)).expect("serialize"));
        },
    );
    // The observability counter must agree with a real serialization.
    assert_eq!(
        crate::observability::stats::serialized_len(&windows),
        Some(with_icons as u64)
    );
}
