//! Hidden-window memory harness (Tier 3 item 2 measurement). Never enters production.
//!
//! Isolation: a standalone Tauri process that owns N HIDDEN webview windows loading the built
//! frontend (`../dist`, same embedded assets as the shell). No AppBar, hooks, tray, taskbar
//! integration, IPC handlers or shell state exist, so every command call from the renderer
//! rejects (the "absent IPC" case). All WebView2 state goes to `--profile <dir>` (a temp dir the
//! caller owns and deletes), never the shell's own WebView2 user-data directory.
//!
//! It measures only its own descendant process tree (host + WebView2 children) and never touches
//! or signals any other process. Output: one JSON object per run on stdout.
//!
//! Build with `--features tauri/custom-protocol`: a dev build loads `devUrl`, not the embedded `dist`.
//!
//! Usage (driver: `node scripts/perf-window-memory.mjs`):
//!   window_memory_harness --profile <dir> [--windows N] [--labels a,b,c] [--settle-ms 8000]
//!                         [--resample-ms 8000] [--destroy-to K] [--scenario name]
#![cfg(windows)]
use std::{
    collections::{BTreeMap, HashMap},
    io::Write,
    path::PathBuf,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};
use tauri::{webview::PageLoadEvent, Theme, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
            TH32CS_SNAPPROCESS,
        },
        ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
        },
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

/// The 17 windows `create_shell_windows` builds eagerly today, in measurement order. The first
/// two are the bars, so N=2 is the always-needed minimum.
const EAGER_LABELS: [&str; 17] = [
    "top-bar",
    "bottom-bar",
    "task-preview",
    "search-panel",
    "stack-popup",
    "process-manager",
    "quick-launch-panel",
    "task-gallery",
    "settings-panel",
    "tray-panel",
    "terminal-panel",
    "command-panel",
    "audio-panel",
    "speech-history-panel",
    "calendar-panel",
    "context-menu-overlay",
    "speech-indicator",
];
/// Labels the shell builds with `.transparent(true)`.
const TRANSPARENT: [&str; 6] = [
    "search-panel",
    "task-preview",
    "task-gallery",
    "stack-popup",
    "context-menu-overlay",
    "speech-indicator",
];
/// Labels the shell builds with `.shadow(false)` (everything else keeps the native shadow).
const NO_SHADOW: [&str; 9] = [
    "top-bar",
    "bottom-bar",
    "search-panel", // opaque build (no backdrop), docked presentation
    "task-preview",
    "task-gallery",
    "stack-popup",
    "context-menu-overlay",
    "speech-indicator",
    "quick-command-notification",
];

#[derive(Default, Clone)]
struct Args {
    profile: PathBuf,
    labels: Vec<String>,
    settle: Duration,
    resample: Duration,
    destroy_to: Option<usize>,
    scenario: String,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        settle: Duration::from_millis(8000),
        resample: Duration::from_millis(8000),
        scenario: "custom".into(),
        ..Args::default()
    };
    let mut count: Option<usize> = None;
    let mut labels: Option<Vec<String>> = None;
    let mut iter = std::env::args().skip(1);
    while let Some(flag) = iter.next() {
        let mut value = || iter.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--profile" => args.profile = PathBuf::from(value()?),
            "--windows" => count = Some(value()?.parse().map_err(|_| "bad --windows")?),
            "--labels" => {
                labels = Some(value()?.split(',').map(str::to_owned).collect());
            }
            "--settle-ms" => {
                args.settle =
                    Duration::from_millis(value()?.parse().map_err(|_| "bad --settle-ms")?)
            }
            "--resample-ms" => {
                args.resample =
                    Duration::from_millis(value()?.parse().map_err(|_| "bad --resample-ms")?)
            }
            "--destroy-to" => {
                args.destroy_to = Some(value()?.parse().map_err(|_| "bad --destroy-to")?)
            }
            "--scenario" => args.scenario = value()?,
            other => return Err(format!("unknown flag {other}")),
        }
    }
    if args.profile.as_os_str().is_empty() {
        return Err("--profile <temp dir> is required (never the shell's own profile)".into());
    }
    args.labels = match (labels, count) {
        (Some(labels), _) => labels,
        (None, Some(n)) if n <= EAGER_LABELS.len() => {
            EAGER_LABELS[..n].iter().map(|s| (*s).to_owned()).collect()
        }
        (None, Some(_)) => return Err("--windows exceeds 17".into()),
        (None, None) => return Err("--windows or --labels is required".into()),
    };
    Ok(args)
}

fn report(value: serde_json::Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

#[derive(Default)]
struct Sample {
    processes: usize,
    private_bytes: u64,
    working_set_bytes: u64,
    by_exe: BTreeMap<String, (usize, u64)>,
    host_private_bytes: u64,
}

fn exe_name(entry: &PROCESSENTRY32W) -> String {
    let len = entry
        .szExeFile
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(entry.szExeFile.len());
    String::from_utf16_lossy(&entry.szExeFile[..len]).to_lowercase()
}

/// Private bytes (commit) and working set of this process plus every descendant. Only reads.
fn sample_tree() -> Result<Sample, String> {
    let own = std::process::id();
    let mut table: Vec<(u32, u32, String)> = Vec::new();
    unsafe {
        let snapshot =
            CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(|e| e.to_string())?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            table.push((
                entry.th32ProcessID,
                entry.th32ParentProcessID,
                exe_name(&entry),
            ));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    let mut children: HashMap<u32, Vec<usize>> = HashMap::new();
    for (index, (_, parent, _)) in table.iter().enumerate() {
        children.entry(*parent).or_default().push(index);
    }
    let mut stack: Vec<u32> = vec![own];
    let mut tree: Vec<(u32, String)> = vec![(own, "host".into())];
    while let Some(pid) = stack.pop() {
        for index in children.get(&pid).into_iter().flatten() {
            let (child, _, name) = &table[*index];
            // conhost.exe is the console of this harness (not WebView2 and not a window cost).
            if *child != own && name != "conhost.exe" && !tree.iter().any(|(seen, _)| seen == child)
            {
                tree.push((*child, name.clone()));
                stack.push(*child);
            }
        }
    }
    let mut sample = Sample::default();
    for (pid, name) in tree {
        let handle: HANDLE =
            match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
                Ok(handle) => handle,
                Err(_) => continue,
            };
        let mut counters = PROCESS_MEMORY_COUNTERS_EX {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let ok = unsafe {
            GetProcessMemoryInfo(
                handle,
                (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX)
                    .cast::<PROCESS_MEMORY_COUNTERS>(),
                std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            )
        };
        let _ = unsafe { CloseHandle(handle) };
        if ok.is_err() {
            continue;
        }
        let private = counters.PrivateUsage as u64;
        sample.processes += 1;
        sample.private_bytes += private;
        sample.working_set_bytes += counters.WorkingSetSize as u64;
        if pid == own {
            sample.host_private_bytes = private;
        }
        let slot = sample.by_exe.entry(name).or_insert((0, 0));
        slot.0 += 1;
        slot.1 += private;
    }
    Ok(sample)
}

fn sample_json(stage: &str, windows: usize, sample: &Sample) -> serde_json::Value {
    serde_json::json!({
        "stage": stage,
        "windows": windows,
        "processes": sample.processes,
        "privateBytes": sample.private_bytes,
        "workingSetBytes": sample.working_set_bytes,
        "hostPrivateBytes": sample.host_private_bytes,
        "webview2PrivateBytes": sample.private_bytes - sample.host_private_bytes,
        "byExe": sample.by_exe.iter().map(|(name, (count, bytes))| (name.clone(), serde_json::json!({"count": count, "privateBytes": bytes}))).collect::<serde_json::Map<_, _>>(),
    })
}

fn build_window(
    app: &tauri::AppHandle,
    label: &str,
    profile: &PathBuf,
    loaded: Arc<AtomicUsize>,
) -> Result<WebviewWindow, tauri::Error> {
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into()))
        .data_directory(profile.clone())
        .always_on_top(true)
        .devtools(false)
        .decorations(false)
        .focused(false)
        .inner_size(360.0, 430.0)
        .maximizable(false)
        .minimizable(false)
        .resizable(false)
        .shadow(!NO_SHADOW.contains(&label))
        .skip_taskbar(true)
        .theme(Some(Theme::Dark))
        .visible(false)
        .on_page_load(move |_, payload| {
            if payload.event() == PageLoadEvent::Finished {
                loaded.fetch_add(1, Ordering::SeqCst);
            }
        });
    if TRANSPARENT.contains(&label) {
        builder = builder.transparent(true);
    }
    builder.build()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = parse_args()?;
    std::fs::create_dir_all(&args.profile)?;
    let loaded = Arc::new(AtomicUsize::new(0));
    let expected = args.labels.len();
    let app = tauri::Builder::default()
        .setup({
            let args = args.clone();
            let loaded = loaded.clone();
            move |app| {
                let handle = app.handle().clone();
                let started = Instant::now();
                let mut windows: Vec<WebviewWindow> = Vec::new();
                for label in &args.labels {
                    windows.push(build_window(&handle, label, &args.profile, loaded.clone())?);
                }
                let args = args.clone();
                let loaded = loaded.clone();
                std::thread::spawn(move || {
                    let deadline = Instant::now() + Duration::from_secs(90);
                    while loaded.load(Ordering::SeqCst) < expected && Instant::now() < deadline {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    let all_loaded = loaded.load(Ordering::SeqCst) >= expected;
                    let load_ms = started.elapsed().as_millis() as u64;
                    let mut stages = Vec::new();
                    std::thread::sleep(args.settle);
                    if let Ok(sample) = sample_tree() {
                        stages.push(sample_json("settled", expected, &sample));
                    }
                    std::thread::sleep(args.resample);
                    if let Ok(sample) = sample_tree() {
                        stages.push(sample_json("resampled", expected, &sample));
                    }
                    if let Some(keep) = args.destroy_to {
                        for window in windows.iter().skip(keep) {
                            let _ = window.destroy();
                        }
                        std::thread::sleep(args.settle);
                        if let Ok(sample) = sample_tree() {
                            stages.push(sample_json("after-destroy", keep.min(expected), &sample));
                        }
                    }
                    report(serde_json::json!({
                        "scenario": args.scenario,
                        "labels": args.labels,
                        "allLoaded": all_loaded,
                        "loadMs": load_ms,
                        "settleMs": args.settle.as_millis() as u64,
                        "resampleMs": args.resample.as_millis() as u64,
                        "stages": stages,
                    }));
                    handle.exit(0);
                });
                // Watchdog: a stuck WebView2 never leaves this process alive.
                let watchdog = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(180));
                    watchdog.exit(3);
                });
                Ok(())
            }
        })
        .build(tauri::generate_context!())?;
    let _ = app.handle();
    app.run(|_, _| {});
    Ok(())
}
