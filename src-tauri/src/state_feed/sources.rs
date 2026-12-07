//! One adapter per topic: reads the existing store at send time. Runs on a topic's dispatcher worker (a
//! plain thread), never on the main thread and never under the hub lock, so blocking reads (disk, COM,
//! UI Automation) are fine here.
//!
//! Rust-side pollers exist only between a topic's demand start and stop: the audio endpoints change
//! outside the process, so the audio dispatcher compares the live state with the last frame it sent every
//! two seconds and notifies only on a difference. The system-status topic polls the same way for the top bar,
//! and the audio-peak topic polls the output peak meter at ~30 Hz for the top bar island waveform.
//! Nothing else polls.

use super::hub::ErrorCode;
use super::StateTopic;
use crate::audio_peak::POLL_INTERVAL_MS;
use serde::Serialize;
use serde_json::Value;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tauri::AppHandle;

/// How often the audio dispatcher compares the endpoints with the last frame while a panel subscribes.
const AUDIO_POLL: Duration = Duration::from_secs(2);

/// How often the system-status dispatcher samples while the top bar subscribes.
const STATUS_POLL: Duration = Duration::from_secs(2);

/// The audio state of the last frame produced (the poll baseline). `None` until the first frame and again
/// after the last subscriber left.
static AUDIO_LAST: Mutex<Option<Value>> = Mutex::new(None);

fn audio_last() -> MutexGuard<'static, Option<Value>> {
    AUDIO_LAST
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn json<T: Serialize>(topic: StateTopic, value: &T) -> Result<Value, ErrorCode> {
    serde_json::to_value(value).map_err(|_| {
        tracing::debug!(topic = topic.name(), "state snapshot did not serialize");
        ErrorCode::Failed
    })
}

fn failed(topic: StateTopic, error: &str) -> ErrorCode {
    // Topic only: a read failure message can name paths or devices.
    tracing::debug!(
        topic = topic.name(),
        error = %crate::observability::one_line(error),
        "state snapshot read failed"
    );
    ErrorCode::Unavailable
}

/// The current payload of `topic`, already projected for `label` where a topic differs per window.
pub(super) fn snapshot(
    app: &AppHandle,
    topic: StateTopic,
    label: &str,
) -> Result<Value, ErrorCode> {
    match topic {
        StateTopic::Settings => {
            let settings = crate::settings::settings_feed_snapshot(app, label)
                .map_err(|error| failed(topic, &error))?;
            json(topic, &settings)
        }
        StateTopic::UiState => {
            let snapshot = crate::ui_state::store_for_app(app)
                .and_then(|store| store.snapshot())
                .map_err(|error| failed(topic, &error.message))?;
            json(topic, &snapshot)
        }
        StateTopic::StackPins => {
            let pins = crate::stack_popup::pinned_folders_snapshot(app)
                .map_err(|error| failed(topic, &error))?;
            json(topic, &pins)
        }
        StateTopic::TaskbarWindows => {
            let snapshot = crate::task_windows::taskbar_windows_snapshot()
                .map_err(|error| failed(topic, &error))?;
            crate::observability::record_payload(
                crate::observability::stats::PayloadKind::TaskbarSnapshot,
                &snapshot,
            );
            json(topic, &snapshot)
        }
        StateTopic::TaskbarLaunchers => {
            let launchers = crate::launchers::pinned_taskbar_launchers_snapshot()
                .map_err(|error| failed(topic, &error))?;
            json(topic, &launchers)
        }
        StateTopic::Audio => {
            // A failed read clears the baseline: the subscriber is now showing an error frame, so the next
            // poll that can read the endpoints must notify even if the state equals the last good one.
            let produced = crate::audio::audio_state_snapshot()
                .map_err(|error| failed(topic, &error))
                .and_then(|state| json(topic, &state));
            settle_audio_baseline(&mut audio_last(), produced)
        }
        StateTopic::TrayIcons => tray_icons(topic),
        StateTopic::QuickCommandHistory => {
            let runs = crate::quick_commands::history_feed_snapshot(app)
                .map_err(|error| failed(topic, &error))?;
            json(topic, &runs)
        }
        StateTopic::SpeechStatus => {
            let status = crate::speech_runtime::status_feed_snapshot(app, label)
                .map_err(|error| failed(topic, &error))?;
            json(topic, &status)
        }
        StateTopic::SpeechHistory => {
            let history = crate::speech_runtime::history_feed_snapshot(app)
                .map_err(|error| failed(topic, &error))?;
            json(topic, &history)
        }
        StateTopic::SpeechModel => {
            let status = crate::speech_runtime::model_feed_snapshot(app)
                .map_err(|error| failed(topic, &error))?;
            json(topic, &status)
        }
        StateTopic::Updater => {
            let status =
                crate::updater::status_feed_snapshot(app).map_err(|error| failed(topic, &error))?;
            json(topic, &status)
        }
        StateTopic::SystemStatus => {
            let status = crate::system_status::snapshot().map_err(|error| failed(topic, &error))?;
            json(topic, &status)
        }
        StateTopic::Media => json(topic, &crate::media_session::snapshot()),
        StateTopic::VirtualDesktops => {
            let desktops =
                crate::virtual_desktop::snapshot().map_err(|error| failed(topic, &error))?;
            json(topic, &desktops)
        }
        // Event driven: the toast poller and the commands in `notification_center` notify the topic.
        StateTopic::NotificationCenter => json(topic, &crate::notification_center::snapshot(app)),
        // The stored value of the last poll; never a second meter read.
        StateTopic::AudioPeak => json(topic, &crate::audio_peak::snapshot()),
        // Saved page and units plus the cached weather reading of the chosen city.
        StateTopic::IslandGlance => {
            let glance = crate::island_glance::snapshot(app)
                .map_err(|error| failed(topic, &error.message))?;
            json(topic, &glance)
        }
    }
}

#[cfg(target_os = "windows")]
fn tray_icons(topic: StateTopic) -> Result<Value, ErrorCode> {
    let icons = crate::system_tray::list_system_tray_icons_blocking()
        .map_err(|error| failed(topic, &error))?;
    json(topic, &icons)
}

#[cfg(not(target_os = "windows"))]
fn tray_icons(topic: StateTopic) -> Result<Value, ErrorCode> {
    json(topic, &Vec::<Value>::new())
}

/// The poll cadence of a topic whose source changes outside the process, if it has one.
pub(super) fn poll_interval(topic: StateTopic) -> Option<Duration> {
    match topic {
        StateTopic::Audio => Some(AUDIO_POLL),
        StateTopic::SystemStatus => Some(STATUS_POLL),
        StateTopic::AudioPeak => Some(Duration::from_millis(POLL_INTERVAL_MS)),
        _ => None,
    }
}

/// Records the outcome of an audio snapshot as the poll baseline: a good value becomes the baseline, a failure clears
/// it (the subscriber is showing an error frame, so the next readable poll must notify even if the state equals the
/// last good one).
fn settle_audio_baseline(
    baseline: &mut Option<Value>,
    produced: Result<Value, ErrorCode>,
) -> Result<Value, ErrorCode> {
    match &produced {
        Ok(value) => *baseline = Some(value.clone()),
        Err(_) => *baseline = None,
    }
    produced
}

/// True when the live audio state differs from the baseline of the last frame (no baseline always differs).
fn audio_changed(baseline: Option<&Value>, live: &Value) -> bool {
    baseline != Some(live)
}

/// One poll tick: true when the live state differs from the last frame (the caller then notifies).
pub(super) fn poll(topic: StateTopic) -> bool {
    match topic {
        StateTopic::Audio => {
            let Ok(state) = crate::audio::audio_state_snapshot() else {
                return false;
            };
            let Ok(live) = serde_json::to_value(&state) else {
                return false;
            };
            audio_changed(audio_last().as_ref(), &live)
        }
        // `round_and_diff` inside: whole-percent values, so jitter below one percent never notifies.
        StateTopic::SystemStatus => crate::system_status::poll_changed(),
        // One meter read, quantised to 0.01: silence and jitter never notify.
        StateTopic::AudioPeak => crate::audio_peak::poll_changed(),
        _ => false,
    }
}

/// A topic gained its first subscriber (`active`) or lost its last one.
pub(super) fn demand_changed(app: &tauri::AppHandle, topic: StateTopic, active: bool) {
    match topic {
        StateTopic::Media if active => crate::media_session::start(app),
        StateTopic::Media => crate::media_session::stop(),
        StateTopic::VirtualDesktops if active => crate::virtual_desktop::start_watcher(app),
        StateTopic::VirtualDesktops => crate::virtual_desktop::stop_watcher(),
        StateTopic::IslandGlance if active => crate::island_glance::start(app),
        StateTopic::IslandGlance => crate::island_glance::stop(),
        StateTopic::Audio if !active => *audio_last() = None,
        StateTopic::SystemStatus if !active => crate::system_status::reset(),
        StateTopic::AudioPeak if !active => crate::audio_peak::reset(),
        StateTopic::TaskbarWindows if active => crate::task_windows::feed_demand_started(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn audio_baseline_follows_good_snapshots_and_poll_notifies_only_on_change() {
        let mut baseline = None;
        let live = json!({"volume": 40});
        assert!(
            audio_changed(baseline.as_ref(), &live),
            "no baseline always differs"
        );
        settle_audio_baseline(&mut baseline, Ok(live.clone())).expect("ok passes through");
        assert!(!audio_changed(baseline.as_ref(), &live));
        assert!(audio_changed(baseline.as_ref(), &json!({"volume": 41})));
    }

    #[test]
    fn a_failed_audio_snapshot_clears_the_baseline_so_an_identical_recovery_notifies() {
        let live = json!({"volume": 40});
        let mut baseline = Some(live.clone());
        let result = settle_audio_baseline(&mut baseline, Err(ErrorCode::Unavailable));
        assert_eq!(result, Err(ErrorCode::Unavailable));
        assert!(baseline.is_none());
        assert!(
            audio_changed(baseline.as_ref(), &live),
            "the recovery equals the last good state but must still reach the subscriber"
        );
    }
}
