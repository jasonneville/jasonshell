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
//!                         [--set-invisible] [--memory-target low|normal]
//!
//! `--set-invisible` calls the controller's `SetIsVisible(false)` on every window once it loaded and
//! `--memory-target low` sets `MemoryUsageTargetLevel` LOW, both exactly like the shell does for a hidden
//! lazy window (docs/audits/2026-12-08-webview-footprint.md section 7). Every sample also carries a
//! per-process-type split of the WebView2 tree (`byType`: browser, gpu, renderer, utility, crashpad).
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
    set_invisible: bool,
    memory_low: Option<bool>,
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
            "--set-invisible" => args.set_invisible = true,
            "--memory-target" => {
                args.memory_low = Some(match value()?.as_str() {
                    "low" => true,
                    "normal" => false,
                    _ => return Err("--memory-target is low or normal".into()),
                })
            }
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
    /// `(pid, exe, private bytes)` of every process in the tree, for the per-type split.
    procs: Vec<(u32, String, u64)>,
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
        sample.procs.push((pid, name.clone(), private));
        let slot = sample.by_exe.entry(name).or_insert((0, 0));
        slot.0 += 1;
        slot.1 += private;
    }
    Ok(sample)
}

/// Splits the WebView2 processes by Chromium process type (`--type=` on the command line; none is the
/// browser process). Reads the command lines through one read-only PowerShell CIM query; any failure
/// yields an empty split rather than a failed run.
fn split_by_type(sample: &Sample) -> BTreeMap<String, (usize, u64)> {
    let pids: Vec<String> = sample
        .procs
        .iter()
        .filter(|(_, name, _)| name == "msedgewebview2.exe")
        .map(|(pid, _, _)| pid.to_string())
        .collect();
    let mut split = BTreeMap::new();
    if pids.is_empty() {
        return split;
    }
    let script = format!(
        "Get-CimInstance Win32_Process | Where-Object {{ @({}) -contains $_.ProcessId }} | Select-Object ProcessId, CommandLine | ConvertTo-Json -Compress",
        pids.join(",")
    );
    let Ok(output) = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
    else {
        return split;
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(text.trim()) else {
        return split;
    };
    let rows = match parsed {
        serde_json::Value::Array(rows) => rows,
        single @ serde_json::Value::Object(_) => vec![single],
        _ => Vec::new(),
    };
    let mut kinds: HashMap<u32, String> = HashMap::new();
    for row in rows {
        let (Some(pid), Some(line)) = (row["ProcessId"].as_u64(), row["CommandLine"].as_str())
        else {
            continue;
        };
        let kind = line
            .split_whitespace()
            .find_map(|part| part.strip_prefix("--type="))
            .map_or("browser", |kind| match kind {
                "gpu-process" => "gpu",
                "renderer" => "renderer",
                "utility" => "utility",
                "crashpad-handler" => "crashpad",
                other => other,
            });
        if let Ok(pid) = u32::try_from(pid) {
            kinds.insert(pid, kind.to_owned());
        }
    }
    for (pid, name, private) in &sample.procs {
        if name != "msedgewebview2.exe" {
            continue;
        }
        let kind = kinds.get(pid).cloned().unwrap_or_else(|| "unknown".into());
        let slot = split.entry(kind).or_insert((0, 0));
        slot.0 += 1;
        slot.1 += private;
    }
    split
}

fn sample_json(stage: &str, windows: usize, sample: &Sample) -> serde_json::Value {
    let by_type = split_by_type(sample);
    serde_json::json!({
        "byType": by_type.iter().map(|(name, (count, bytes))| (name.clone(), serde_json::json!({"count": count, "privateBytes": bytes}))).collect::<serde_json::Map<_, _>>(),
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

/// Applies the shell's hidden-window residency (`lazy_windows.rs`) to a loaded harness window.
fn apply_residency(window: &WebviewWindow, set_invisible: bool, memory_low: Option<bool>) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL,
    };
    use windows::core::Interface;
    let _ = window.with_webview(move |platform| {
        // SAFETY: the controller belongs to this live window and the closure runs on its UI thread.
        unsafe {
            let controller = platform.controller();
            if set_invisible {
                let _ = controller.SetIsVisible(false);
            }
            if let Some(low) = memory_low {
                let _ = controller
                    .CoreWebView2()
                    .and_then(|core| core.cast::<ICoreWebView2_19>())
                    .and_then(|core| {
                        core.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL(
                            i32::from(low),
                        ))
                    });
            }
        }
    });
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
                    if args.set_invisible || args.memory_low.is_some() {
                        for window in &windows {
                            apply_residency(window, args.set_invisible, args.memory_low);
                        }
                    }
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
                        "setInvisible": args.set_invisible,
                        "memoryTargetLow": args.memory_low,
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
