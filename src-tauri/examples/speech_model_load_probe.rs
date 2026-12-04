//! Speech model load/memory probe. Never enters production.
//!
//! One process = one measured run, so ORT environment init is included in the first load. It loads
//! the packaged Parakeet TDT model read-only from `--model <dir>`, times the load, times the first
//! and a warm transcription of generated non-sensitive audio (a low-amplitude tone), then drops the
//! model and reports whether the process gave memory back. Output: one JSON object on stdout.
//!
//! Caveats: only `first_transcribe_1s_ms` is a true first call; the 5 s call runs second
//! (`second_call_5s_ms`). `peak_*` come from the OS peak counters (high-water marks for the whole
//! process, sampled at that moment). The ORT environment and allocator may keep a residual after the
//! drop, so `after_drop` minus `baseline` is that residual, not what could be reclaimed.
//!
//! Variants (`--variant`):
//! - `default`: `from_pretrained(dir, None)`, identical to production (ORT Level3, 4 intra threads,
//!   1 inter thread).
//! - `threads`: intra threads = 8 (half of the 16 logical cores on the reference machine; the
//!   logical count is read at runtime and halved, so it follows the host).
//! - `optcache`: `with_optimized_model_path` into `--cache-dir`. parakeet-rs 0.3.7 always loads the
//!   original `encoder-model.int8.onnx` / `decoder_joint-model.int8.onnx` by fixed name and offers no
//!   hook to point the session at the saved optimized file, so a later run cannot load the cache
//!   without forking the crate. This variant therefore only reports whether writing the optimized
//!   graph changes load time; `cache_files` lists what ORT wrote. Level3 is already the crate default.
//!
//! Usage (driver: `node scripts/perf-speech-model-load.mjs`):
//!   speech_model_load_probe --variant default|threads|optcache [--model <dir>] [--cache-dir <dir>]
#![cfg(windows)]
use parakeet_rs::{ExecutionConfig, ParakeetTDT, Transcriber};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use windows::Win32::System::{
    ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX},
    Threading::GetCurrentProcess,
};

const RATE: u32 = 16_000;

fn memory() -> serde_json::Value {
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the pseudo-handle is always valid; `counters` is a correctly sized, initialised
    // PROCESS_MEMORY_COUNTERS_EX whose prefix is a PROCESS_MEMORY_COUNTERS.
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
    };
    if ok.is_err() {
        return serde_json::Value::Null;
    }
    serde_json::json!({
        "working_set_mb": mb(counters.WorkingSetSize as u64),
        "private_mb": mb(counters.PrivateUsage as u64),
        "peak_working_set_mb": mb(counters.PeakWorkingSetSize as u64),
        "peak_pagefile_mb": mb(counters.PeakPagefileUsage as u64),
    })
}

fn mb(bytes: u64) -> f64 {
    (bytes as f64 / 1_048_576.0 * 10.0).round() / 10.0
}

fn ms(duration: Duration) -> f64 {
    (duration.as_secs_f64() * 1000.0 * 10.0).round() / 10.0
}

fn tone(seconds: usize) -> Vec<f32> {
    (0..RATE as usize * seconds)
        .map(|i| 0.02 * (i as f32 * 440.0 * std::f32::consts::TAU / RATE as f32).sin())
        .collect()
}

fn timed_transcribe(
    model: &mut ParakeetTDT,
    seconds: usize,
) -> Result<(f64, serde_json::Value), String> {
    let audio = tone(seconds);
    let started = Instant::now();
    model
        .transcribe_samples(audio, RATE, 1, None)
        .map_err(|error| format!("transcribe {seconds}s failed: {error}"))?;
    Ok((ms(started.elapsed()), memory()))
}

fn config(variant: &str, cache_dir: Option<PathBuf>) -> Result<Option<ExecutionConfig>, String> {
    match variant {
        "default" => Ok(None),
        "threads" => {
            let logical = std::thread::available_parallelism().map_or(2, |n| n.get());
            Ok(Some(
                ExecutionConfig::new().with_intra_threads((logical / 2).max(1)),
            ))
        }
        "optcache" => {
            let dir = cache_dir.ok_or("--cache-dir required for optcache")?;
            // The crate builds two sessions (encoder, then decoder_joint) from one closure; a
            // counter keeps their optimized files from overwriting each other.
            let count = AtomicUsize::new(0);
            Ok(Some(ExecutionConfig::new().with_custom_configure(
                move |builder| {
                    let index = count.fetch_add(1, Ordering::Relaxed);
                    Ok(builder.with_optimized_model_path(
                        dir.join(format!("session-{index}.optimized.onnx")),
                    )?)
                },
            )))
        }
        other => Err(format!("unknown variant {other}")),
    }
}

fn run() -> Result<serde_json::Value, String> {
    let mut variant = "default".to_owned();
    let mut model_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("resources/speech-models/parakeet-tdt-0.6b-v2-int8");
    let mut cache_dir = None;
    let mut iter = std::env::args().skip(1);
    while let Some(flag) = iter.next() {
        let mut value = || iter.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--variant" => variant = value()?,
            "--model" => model_dir = PathBuf::from(value()?),
            "--cache-dir" => cache_dir = Some(PathBuf::from(value()?)),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    let exec = config(&variant, cache_dir.clone())?;
    let baseline = memory();

    let started = Instant::now();
    let mut model =
        ParakeetTDT::from_pretrained(&model_dir, exec).map_err(|e| format!("load failed: {e}"))?;
    let load_ms = ms(started.elapsed());
    let after_load = memory();

    let (first_1s_ms, after_first_1s) = timed_transcribe(&mut model, 1)?;
    let (second_call_5s_ms, after_second_call_5s) = timed_transcribe(&mut model, 5)?;
    let (warm_1s_ms, _) = timed_transcribe(&mut model, 1)?;
    let (warm_5s_ms, after_warm) = timed_transcribe(&mut model, 5)?;

    drop(model);
    std::thread::sleep(Duration::from_secs(1));
    let after_drop_1s = memory();
    std::thread::sleep(Duration::from_secs(4));
    let after_drop_5s = memory();

    let cache_files = cache_dir
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| {
                    serde_json::json!({
                        "name": entry.file_name().to_string_lossy(),
                        "mb": mb(entry.metadata().map_or(0, |m| m.len())),
                    })
                })
                .collect::<Vec<_>>()
        });

    Ok(serde_json::json!({
        "variant": variant,
        "load_ms": load_ms,
        "first_transcribe_1s_ms": first_1s_ms,
        "second_call_5s_ms": second_call_5s_ms,
        "warm_transcribe_1s_ms": warm_1s_ms,
        "warm_transcribe_5s_ms": warm_5s_ms,
        "memory": {
            "baseline": baseline,
            "after_load": after_load,
            "after_first_1s": after_first_1s,
            "after_second_call_5s": after_second_call_5s,
            "after_warm": after_warm,
            "after_drop_1s": after_drop_1s,
            "after_drop_5s": after_drop_5s,
        },
        "cache_files": cache_files,
    }))
}

fn main() {
    match run() {
        Ok(json) => println!("{json}"),
        Err(error) => {
            println!("{}", serde_json::json!({ "error": error }));
            std::process::exit(1);
        }
    }
}
