//! Real WebView2 check of lazy window creation (Tier 3 item 2). Never enters production.
//!
//! What it proves, against a real event loop and the real built frontend:
//! * a lazy window built from a `run_on_main_thread` closure with the PRODUCTION builder
//!   (`shell_windows::build_lazy_window`, included by path, not a copy) does not deadlock;
//! * it is created hidden and carries exactly the settings of today's eager builders
//!   (title, logical size, resizable, undecorated, hidden);
//! * the real renderer (`src/App.svelte` -> surface -> `surface_ready`) reports its own
//!   label and instance id back, which is the handshake the registry waits for;
//! * destroy -> `Destroyed` event -> re-create of the same label works, repeatedly;
//! * first-open latency (build call -> `surface_ready` received) with the five eager windows
//!   already alive, as in the shell.
//!
//! Isolation: standalone process, no AppBar/hooks/tray/taskbar, no registry glue and no IPC
//! other than a local `surface_ready`. WebView2 state lives in `--profile <dir>` through
//! `WEBVIEW2_USER_DATA_FOLDER` (the production builder sets no data directory), so the
//! shell's own profile is never opened. Windows are never shown. Only this process's own
//! windows are created and destroyed.
//!
//! Build with `--features tauri/custom-protocol` (a dev build loads `devUrl`, not the embedded `dist`).
//!
//!   lazy_window_native --profile <dir> [--labels audio-panel,task-preview,settings-panel] [--reps 7]
#![cfg(windows)]
#![allow(dead_code)]

#[path = "../src/layout.rs"]
mod layout;
mod contracts {
    pub mod surfaces {
        pub const QUICK_COMMAND_NOTIFICATION: &str = "quick-command-notification";
    }
}
/// Only the eager `quick-command-notification` builder (not part of this check) calls this.
mod quick_command_notification {
    pub fn renderer_navigating(_app: &tauri::AppHandle) {}
}
#[path = "../src/shell_windows.rs"]
mod shell_windows;

use std::{
    collections::HashMap,
    io::Write,
    path::PathBuf,
    sync::{mpsc, Mutex},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Manager, WindowEvent};

/// label -> (title, logical width, logical height, resizable): the settings of the pre-lazy builders.
const EXPECTED: [(&str, &str, f64, f64, bool); 12] = [
    (
        "task-preview",
        "JasonShell Task Preview",
        332.0,
        228.0,
        false,
    ),
    ("stack-popup", "JasonShell Stack", 980.0, 430.0, false),
    (
        "process-manager",
        "JasonShell Process Manager",
        720.0,
        520.0,
        false,
    ),
    (
        "quick-launch-panel",
        "JasonShell Quick Launch",
        360.0,
        360.0,
        false,
    ),
    (
        "task-gallery",
        "JasonShell Task Gallery",
        160.0,
        32.4,
        false,
    ),
    ("settings-panel", "JasonShell Settings", 440.0, 520.0, false),
    ("tray-panel", "JasonShell Tray", 252.0, 220.0, false),
    ("terminal-panel", "JasonShell Terminal", 860.0, 520.0, true),
    ("command-panel", "JasonShell Commands", 460.0, 420.0, true),
    ("audio-panel", "JasonShell Sound", 320.0, 430.0, false),
    (
        "speech-history-panel",
        "JasonShell Speech History",
        360.0,
        430.0,
        false,
    ),
    ("calendar-panel", "JasonShell Calendar", 360.0, 430.0, false),
];

type Report = (String, u64);

struct Channels {
    ready: Mutex<mpsc::Sender<Report>>,
    destroyed: Mutex<mpsc::Sender<Report>>,
    /// The real renderer must name the instance the registry handed it.
    live: Mutex<HashMap<String, u64>>,
}

/// Stand-in for `lazy_windows::surface_ready` with the same wire shape (`instanceId`).
#[tauri::command]
fn surface_ready(window: tauri::WebviewWindow, instance_id: u64) {
    let state = window.state::<Channels>();
    let current = state
        .live
        .lock()
        .ok()
        .and_then(|live| live.get(window.label()).copied());
    if current == Some(instance_id) {
        if let Ok(sender) = state.ready.lock() {
            let _ = sender.send((window.label().to_owned(), instance_id));
        }
    }
}

fn report(value: serde_json::Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    values[values.len() / 2]
}

fn run_on_main<T: Send + 'static>(
    app: &AppHandle,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(work());
    })
    .map_err(|error| error.to_string())?;
    rx.recv_timeout(Duration::from_secs(20))
        .map_err(|_| "UI thread did not run the job within 20 s (deadlock?)".to_owned())
}

fn parse_args() -> Result<(PathBuf, Vec<String>, usize), String> {
    let mut profile = None;
    let mut labels = vec![
        "audio-panel".to_owned(),
        "task-preview".into(),
        "settings-panel".into(),
    ];
    let mut reps = 7;
    let mut iter = std::env::args().skip(1);
    while let Some(flag) = iter.next() {
        let value = iter.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--profile" => profile = Some(PathBuf::from(value)),
            "--labels" => labels = value.split(',').map(str::to_owned).collect(),
            "--reps" => reps = value.parse().map_err(|_| "bad --reps")?,
            other => return Err(format!("unknown flag {other}")),
        }
    }
    let profile = profile.ok_or("--profile <temp dir> is required (never the shell's profile)")?;
    Ok((profile, labels, reps))
}

fn measure(
    app: &AppHandle,
    labels: &[String],
    reps: usize,
    ready: &mpsc::Receiver<Report>,
    destroyed: &mpsc::Receiver<Report>,
) -> Result<serde_json::Value, String> {
    // Startup shape: exactly the eager windows exist, no lazy one.
    let mut existing: Vec<String> = app.webview_windows().keys().cloned().collect();
    existing.sort();
    let mut eager = [
        "bottom-bar",
        "context-menu-overlay",
        "search-panel",
        "speech-indicator",
        "top-bar",
    ];
    eager.sort_unstable();
    if existing != eager {
        return Err(format!(
            "startup windows are {existing:?}, expected exactly {eager:?}"
        ));
    }
    let mut instance: u64 = 0;
    let mut results = Vec::new();
    for label in labels {
        let expected = EXPECTED
            .iter()
            .find(|entry| entry.0 == label)
            .ok_or_else(|| format!("{label} is not a lazy window"))?;
        let (mut build_ms, mut ready_ms) = (Vec::new(), Vec::new());
        for rep in 0..reps {
            instance += 1;
            let id = instance;
            let started = Instant::now();
            let ui = app.clone();
            let name = label.clone();
            let verify = rep == 0;
            let built = run_on_main(app, move || -> Result<f64, String> {
                if ui.get_webview_window(&name).is_some() {
                    return Err(format!("{name} exists before its first open"));
                }
                let window =
                    shell_windows::build_lazy_window::<tauri::Wry, _>(&ui, &name, id, None)
                        .map_err(|error| error.to_string())?;
                let built_ms = started.elapsed().as_secs_f64() * 1000.0;
                ui.state::<Channels>()
                    .live
                    .lock()
                    .map_err(|_| "poisoned")?
                    .insert(name.clone(), id);
                let sender = ui
                    .state::<Channels>()
                    .destroyed
                    .lock()
                    .map_err(|_| "poisoned")?
                    .clone();
                let destroyed_label = name.clone();
                window.on_window_event(move |event| {
                    if matches!(event, WindowEvent::Destroyed) {
                        let _ = sender.send((destroyed_label.clone(), id));
                    }
                });
                if verify {
                    let scale = window.scale_factor().map_err(|e| e.to_string())?;
                    let size = window
                        .inner_size()
                        .map_err(|e| e.to_string())?
                        .to_logical::<f64>(scale);
                    let problems = [
                        (window.title().map_err(|e| e.to_string())? != expected.1)
                            .then_some("title"),
                        ((size.width - expected.2).abs() > 1.5
                            || (size.height - expected.3).abs() > 1.5)
                            .then_some("size"),
                        (window.is_resizable().map_err(|e| e.to_string())? != expected.4)
                            .then_some("resizable"),
                        window
                            .is_decorated()
                            .map_err(|e| e.to_string())?
                            .then_some("decorated"),
                        window
                            .is_visible()
                            .map_err(|e| e.to_string())?
                            .then_some("visible"),
                    ];
                    let problems: Vec<_> = problems.into_iter().flatten().collect();
                    if !problems.is_empty() {
                        return Err(format!("{name}: builder settings differ: {problems:?}"));
                    }
                }
                Ok(built_ms)
            })??;
            let (got_label, got_instance) = ready
                .recv_timeout(Duration::from_secs(30))
                .map_err(|_| format!("{label} never reported surface_ready"))?;
            if (got_label.as_str(), got_instance) != (label.as_str(), id) {
                return Err(format!(
                    "handshake named {got_label}#{got_instance}, expected {label}#{id}"
                ));
            }
            build_ms.push(built);
            ready_ms.push(started.elapsed().as_secs_f64() * 1000.0);
            // Teardown, then the next rep re-creates the same label.
            let ui = app.clone();
            let name = label.clone();
            run_on_main(app, move || -> Result<(), String> {
                ui.get_webview_window(&name)
                    .ok_or_else(|| format!("{name} vanished"))?
                    .destroy()
                    .map_err(|error| error.to_string())
            })??;
            let (gone, gone_instance) = destroyed
                .recv_timeout(Duration::from_secs(20))
                .map_err(|_| format!("{label} Destroyed event never arrived"))?;
            if (gone.as_str(), gone_instance) != (label.as_str(), id) {
                return Err(format!(
                    "Destroyed named {gone}#{gone_instance}, expected {label}#{id}"
                ));
            }
            if app.get_webview_window(label).is_some() {
                return Err(format!("{label} still registered after Destroyed"));
            }
        }
        let first = ready_ms[0];
        let warm: Vec<f64> = ready_ms[1..].to_vec();
        results.push(serde_json::json!({
            "label": label,
            "reps": reps,
            "buildCallMsMedian": median(&mut build_ms.clone()),
            "firstOpenToReadyMs": first,
            "recreateToReadyMsMedian": if warm.is_empty() { None } else { Some(median(&mut warm.clone())) },
            "allReadyMs": ready_ms,
        }));
    }
    Ok(serde_json::json!(results))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (profile, labels, reps) = parse_args()?;
    std::fs::create_dir_all(&profile)?;
    // The production builder sets no data directory; WebView2 honours this override.
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &profile);
    let (ready_tx, ready_rx) = mpsc::channel::<Report>();
    let (destroyed_tx, destroyed_rx) = mpsc::channel::<Report>();
    let app = tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![surface_ready])
        .manage(Channels {
            ready: Mutex::new(ready_tx),
            destroyed: Mutex::new(destroyed_tx),
            live: Mutex::new(HashMap::new()),
        })
        .setup(move |app| {
            // The shell's startup shape: only the eager windows exist when the first lazy open arrives.
            shell_windows::create_shell_windows(app)?;
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(5));
                let outcome = measure(&handle, &labels, reps, &ready_rx, &destroyed_rx);
                match outcome {
                    Ok(results) => {
                        report(serde_json::json!({"ok": true, "eagerWindows": handle.webview_windows().len(), "results": results}));
                        handle.exit(0);
                    }
                    Err(error) => {
                        report(serde_json::json!({"ok": false, "error": error}));
                        handle.exit(1);
                    }
                }
            });
            let watchdog = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(240));
                watchdog.exit(3);
            });
            Ok(())
        })
        .build(tauri::generate_context!())?;
    app.run(|_, _| {});
    Ok(())
}
