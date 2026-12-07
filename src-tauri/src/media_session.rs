//! Source of the `media` feed topic: the system now-playing session (GlobalSystemMediaTransportControls) for the
//! top-bar widget, plus the `media_control` command.
//!
//! One named MTA worker thread owns every WinRT object. It exists only while the top bar subscribes (the feed's
//! demand hook starts and stops it) and is purely event driven: it blocks on a channel that the WinRT handlers
//! (`SessionsChanged`, `CurrentSessionChanged`, and per chosen session `MediaPropertiesChanged` and
//! `PlaybackInfoChanged`) feed, rebuilds the snapshot on each event and notifies the feed. Nothing is persisted
//! and track text and art are never logged. Pure selection and sanitising rules are in [`model`]. The session also
//! carries the source app's icon and the track's art (icon-store URLs) plus a two-colour art palette
//! ([`palette`]). The thumbnail is decoded inside the refresh within a 1.5 s budget (failure means no art, never a
//! failed feed) and cached per track, so playback-state events do not decode again.
//!
//! Every worker carries a generation. `start` and `stop` mint a new one under the `LATEST` lock, and a worker may
//! publish or clear the snapshot only while its generation is still the current one, so a worker that is slow to
//! exit can never overwrite or erase the session of its successor.

#[cfg(target_os = "windows")]
mod art;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod art_policy;
mod model;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod palette;

pub use model::MediaSnapshot;

use crate::ipc::IpcError;
use crate::sync_ext::LockExt;
use model::MediaSession;
use serde::Deserialize;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use tauri::{AppHandle, WebviewWindow};

/// How long a control request waits for the worker before it reports a timeout.
const CONTROL_WAIT: Duration = Duration::from_secs(3);

/// A transport control the top bar can request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum MediaAction {
    PlayPause,
    Next,
    Previous,
}

enum ControlError {
    Unavailable,
    Failed,
}

enum Msg {
    Refresh,
    Stop,
    Control(MediaAction, Sender<Result<(), ControlError>>),
}

/// The published session and the generation allowed to write it.
struct Latest {
    generation: u64,
    session: Option<MediaSession>,
}

static LATEST: Mutex<Latest> = Mutex::new(Latest {
    generation: 0,
    session: None,
});
/// The running worker's `(generation, mailbox)`, if any.
static WORKER: Mutex<Option<(u64, Sender<Msg>)>> = Mutex::new(None);
/// Intentionally never drained: the exit policy is detach (the feed stops the worker through demand, and the
/// graceful exit's deadline ends the process whether or not it finished).
static WORKERS: OnceLock<crate::shutdown_workers::WorkerGroup> = OnceLock::new();

type Notify = Arc<dyn Fn() + Send + Sync>;

/// What a worker body receives: its generation, mailbox and the way to tell the feed.
pub(crate) struct Worker {
    generation: u64,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    notify: Notify,
}

impl Worker {
    /// Stores `next` and notifies when it differs from what subscribers last saw. Ignored once this worker's
    /// generation is no longer the current one.
    fn publish(&self, next: Option<MediaSession>) {
        let changed = {
            let mut latest = LATEST.lock_or_recover();
            if latest.generation != self.generation || latest.session == next {
                false
            } else {
                latest.session = next;
                true
            }
        };
        if changed {
            (self.notify)();
        }
    }
}

/// Everything waiting in a worker's mailbox, coalesced.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
struct Pending {
    refresh: bool,
    stop: bool,
    controls: Vec<(MediaAction, Sender<Result<(), ControlError>>)>,
}

/// Takes `first` plus whatever else is already queued (never waits): refreshes merge into one flag, controls keep
/// their order, and nothing after a `Stop` is read.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn gather(rx: &Receiver<Msg>, first: Msg) -> Pending {
    let mut pending = Pending {
        refresh: false,
        stop: false,
        controls: Vec::new(),
    };
    let mut next = Some(first);
    while let Some(message) = next.take() {
        match message {
            Msg::Refresh => pending.refresh = true,
            Msg::Stop => {
                pending.stop = true;
                break;
            }
            Msg::Control(action, reply) => pending.controls.push((action, reply)),
        }
        next = rx.try_recv().ok();
    }
    pending
}

/// The current snapshot for a subscriber: `{session: null}` while no worker runs or nothing plays.
pub fn snapshot() -> MediaSnapshot {
    MediaSnapshot {
        session: LATEST.lock_or_recover().session.clone(),
    }
}

/// The topic gained its first subscriber: start the worker (idempotent).
pub(crate) fn start(app: &AppHandle) {
    let app = app.clone();
    let notify: Notify = Arc::new(move || {
        crate::state_feed::notify(&app, crate::state_feed::StateTopic::Media);
    });
    start_with(platform::run, notify);
}

/// Starts a worker running `run` unless one is registered. True when a worker was spawned.
fn start_with(run: fn(Worker), notify: Notify) -> bool {
    let mut slot = WORKER.lock_or_recover();
    if slot.is_some() {
        return false;
    }
    let generation = {
        let mut latest = LATEST.lock_or_recover();
        latest.generation += 1;
        latest.session = None;
        latest.generation
    };
    let (tx, rx) = mpsc::channel();
    let worker = Worker {
        generation,
        tx: tx.clone(),
        rx,
        notify,
    };
    let spawned =
        WORKERS
            .get_or_init(Default::default)
            .spawn_named("jasonshell-media-session", move || {
                run(worker);
                end_of_run(generation);
            });
    match spawned {
        Ok(()) => {
            *slot = Some((generation, tx));
            true
        }
        Err(_) => {
            tracing::warn!("media session worker could not start");
            false
        }
    }
}

/// A worker body returned (stopped, or it could not reach the session manager): forget its mailbox and session,
/// but only if it is still the registered generation, so the next subscribe can start a fresh worker.
fn end_of_run(generation: u64) {
    {
        let mut slot = WORKER.lock_or_recover();
        if slot
            .as_ref()
            .is_some_and(|(current, _)| *current == generation)
        {
            *slot = None;
        }
    }
    let mut latest = LATEST.lock_or_recover();
    if latest.generation == generation {
        latest.session = None;
    }
}

/// The topic lost its last subscriber (or the app is exiting): stop the worker and forget the session.
pub(crate) fn stop() {
    let running = WORKER.lock_or_recover().take();
    {
        let mut latest = LATEST.lock_or_recover();
        latest.generation += 1;
        latest.session = None;
    }
    if let Some((_, tx)) = running {
        let _ = tx.send(Msg::Stop);
    }
}

fn request_control(action: MediaAction) -> Result<(), IpcError> {
    request_control_within(action, CONTROL_WAIT)
}

fn request_control_within(action: MediaAction, wait: Duration) -> Result<(), IpcError> {
    let tx = WORKER
        .lock_or_recover()
        .as_ref()
        .map(|(_, tx)| tx.clone())
        .ok_or_else(|| IpcError::unavailable("No media session"))?;
    let (reply, answer) = mpsc::channel();
    tx.send(Msg::Control(action, reply))
        .map_err(|_| IpcError::unavailable("No media session"))?;
    match answer.recv_timeout(wait) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(ControlError::Unavailable)) => {
            Err(IpcError::unavailable("That media control is not available"))
        }
        Ok(Err(ControlError::Failed)) => Err(IpcError::internal("Media control failed")),
        Err(RecvTimeoutError::Disconnected) => Err(IpcError::unavailable("No media session")),
        Err(RecvTimeoutError::Timeout) => Err(IpcError::timeout("Media session did not respond")),
    }
}

/// Plays, pauses or skips the chosen media session. Top bar and island panel only; refused once the exit is accepted.
#[tauri::command]
#[specta::specta]
pub async fn media_control(
    window: WebviewWindow,
    app: AppHandle,
    action: MediaAction,
) -> Result<(), IpcError> {
    crate::ipc::policy::authorize(&window, "media_control")?;
    crate::graceful_exit::while_running(&app, || ()).map_err(IpcError::unavailable)?;
    crate::ipc::blocking::run_blocking_ipc("media_control", move || request_control(action)).await
}

#[cfg(target_os = "windows")]
mod platform {
    use super::art_policy::ArtCache;
    use super::model::{
        choose_session, display_app_name, sanitize_text, status_from_raw, ArtPalette, Candidate,
        MediaSession, MAX_TEXT_CHARS,
    };
    use super::{art, gather, ControlError, MediaAction, Msg, Worker};
    use crate::icon_store::IconRef;
    use std::hash::{Hash, Hasher};
    use std::sync::mpsc::{self, RecvTimeoutError, Sender};
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use windows::{
        core::{IUnknown, Interface},
        Foundation::TypedEventHandler,
        Media::Control::{
            GlobalSystemMediaTransportControlsSession as Session,
            GlobalSystemMediaTransportControlsSessionManager as Manager,
            GlobalSystemMediaTransportControlsSessionMediaProperties as Properties,
        },
        Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
    };
    use windows_future::{AsyncOperationCompletedHandler, IAsyncInfo};

    /// How long a media-properties read may take before the last known text is kept.
    const PROPERTIES_WAIT: Duration = Duration::from_secs(2);
    /// Most one thumbnail open + decode may take.
    const ART_WAIT: Duration = Duration::from_millis(1500);
    /// One refresh (properties read plus art decode) stays within this; the art decode gets what the properties
    /// read left, and is skipped (and retried later) when less than [`MIN_ART_BUDGET`] remains.
    const REFRESH_BUDGET: Duration = Duration::from_secs(2);
    const MIN_ART_BUDGET: Duration = Duration::from_millis(300);

    /// What the worker keeps of the current track's art. The icon reference is re-interned only when the store
    /// has dropped the blob, so a build does not copy the PNG.
    struct ArtEntry {
        png: Arc<[u8]>,
        palette: Option<ArtPalette>,
        icon: Option<IconRef>,
    }

    type ArtState = ArtCache<ArtEntry>;

    /// `(art_url, palette)` for track `key`; reads the thumbnail only when the policy says so, within `budget`.
    fn art_fields(
        art: &mut ArtState,
        key: u64,
        properties: &Properties,
        budget: Duration,
    ) -> (String, Option<ArtPalette>) {
        let entry = art.resolve(key, Instant::now(), || {
            if budget < MIN_ART_BUDGET {
                return None;
            }
            art::read_art(properties, budget.min(ART_WAIT)).map(|read| ArtEntry {
                png: Arc::from(read.png),
                palette: read.palette,
                icon: None,
            })
        });
        let Some(entry) = entry else {
            return (String::new(), None);
        };
        let store = crate::icon_store::global();
        if !entry
            .icon
            .as_ref()
            .is_some_and(|icon| store.is_retained(icon))
        {
            entry.icon = store.intern_png(entry.png.to_vec());
        }
        match entry.icon.as_ref() {
            Some(icon) => (
                crate::icon_store::url_or_empty(Some(icon)),
                entry.palette.clone(),
            ),
            None => (String::new(), None),
        }
    }

    fn track_key(app_id: &str, title: &str, artist: &str, album: Option<&str>) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (app_id, title, artist, album).hash(&mut hasher);
        hasher.finish()
    }

    /// Icon-store URL of the source app's icon, `""` when it has none (cached per app id, failures too).
    fn app_icon_url(app_id: &str) -> String {
        let key = format!("aumid:{app_id}");
        let resolved =
            crate::icon_store::global().resolve(crate::icon_store::IconSource::Media, &key, || {
                art::app_icon_png(app_id)
            });
        crate::icon_store::url_or_empty(resolved.icon.as_ref())
    }

    /// A chosen session with its two event registrations.
    struct Tracked {
        session: Session,
        properties_token: i64,
        playback_token: i64,
    }

    impl Tracked {
        fn new(session: Session, tx: &Sender<Msg>) -> Option<Self> {
            let on_properties = tx.clone();
            let properties_token = session
                .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = on_properties.send(Msg::Refresh);
                    Ok(())
                }))
                .ok()?;
            let on_playback = tx.clone();
            let Ok(playback_token) =
                session.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                    let _ = on_playback.send(Msg::Refresh);
                    Ok(())
                }))
            else {
                let _ = session.RemoveMediaPropertiesChanged(properties_token);
                return None;
            };
            Some(Self {
                session,
                properties_token,
                playback_token,
            })
        }

        fn release(self) {
            let _ = self
                .session
                .RemoveMediaPropertiesChanged(self.properties_token);
            let _ = self.session.RemovePlaybackInfoChanged(self.playback_token);
        }
    }

    /// COM object identity: equal `IUnknown` pointers, whichever wrapper or interface reached them.
    fn same_object(a: &Session, b: &Session) -> bool {
        match (a.cast::<IUnknown>(), b.cast::<IUnknown>()) {
            (Ok(a), Ok(b)) => a.as_raw() == b.as_raw(),
            _ => false,
        }
    }

    struct ComGuard(bool);

    impl ComGuard {
        fn enter() -> Self {
            // SAFETY: balanced by `CoUninitialize` in `Drop` only when this call succeeded.
            Self(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: pairs the successful `CoInitializeEx` of this thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    pub(super) fn run(worker: Worker) {
        let _com = ComGuard::enter();
        let Ok(manager) = Manager::RequestAsync().and_then(|operation| operation.get()) else {
            return;
        };
        let on_sessions = worker.tx.clone();
        let sessions_token = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
            let _ = on_sessions.send(Msg::Refresh);
            Ok(())
        }));
        let on_current = worker.tx.clone();
        let current_token = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            let _ = on_current.send(Msg::Refresh);
            Ok(())
        }));
        let mut tracked: Option<Tracked> = None;
        let mut shown: Option<MediaSession> = None;
        let mut art = ArtState::new();
        refresh(&worker, &manager, &mut tracked, &mut shown, &mut art);
        loop {
            // Blocks on the mailbox; only while a failed art read is outstanding does it wake itself once, when
            // the retry is due (never polls otherwise).
            let first = match art.retry_in(Instant::now()) {
                Some(wait) => match worker.rx.recv_timeout(wait) {
                    Ok(message) => message,
                    Err(RecvTimeoutError::Timeout) => {
                        art.disarm();
                        Msg::Refresh
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                },
                None => match worker.rx.recv() {
                    Ok(message) => message,
                    Err(_) => break,
                },
            };
            // Controls and Stop queued behind a slow refresh run first; the refreshes collapse into one.
            let pending = gather(&worker.rx, first);
            for (action, reply) in pending.controls {
                let _ = reply.send(control(tracked.as_ref().map(|t| &t.session), action));
            }
            if pending.stop {
                break;
            }
            if pending.refresh {
                refresh(&worker, &manager, &mut tracked, &mut shown, &mut art);
            }
        }
        if let Some(old) = tracked.take() {
            old.release();
        }
        if let Ok(token) = sessions_token {
            let _ = manager.RemoveSessionsChanged(token);
        }
        if let Ok(token) = current_token {
            let _ = manager.RemoveCurrentSessionChanged(token);
        }
    }

    fn refresh(
        worker: &Worker,
        manager: &Manager,
        tracked: &mut Option<Tracked>,
        shown: &mut Option<MediaSession>,
        art: &mut ArtState,
    ) {
        let chosen = pick(manager);
        let same = matches!((&*tracked, &chosen), (Some(t), Some(c)) if same_object(&t.session, c));
        if !same {
            if let Some(old) = tracked.take() {
                old.release();
            }
            if let Some(session) = chosen {
                *tracked = Tracked::new(session, &worker.tx);
            }
        }
        let next = tracked
            .as_ref()
            .and_then(|t| build(&t.session, shown.as_ref(), art));
        if next.is_none() {
            art.reset();
        }
        shown.clone_from(&next);
        worker.publish(next);
    }

    /// The session to show: the OS-current one by object identity, else by id while listed, else the first
    /// playing one, else the first.
    fn pick(manager: &Manager) -> Option<Session> {
        let list = manager.GetSessions().ok()?;
        let mut sessions = Vec::new();
        let mut candidates = Vec::new();
        for session in list {
            let Ok(id) = session.SourceAppUserModelId() else {
                continue;
            };
            let raw = session
                .GetPlaybackInfo()
                .and_then(|info| info.PlaybackStatus())
                .map_or(-1, |status| status.0);
            candidates.push(Candidate {
                id: id.to_string(),
                status: status_from_raw(raw),
            });
            sessions.push(session);
        }
        let current = manager.GetCurrentSession().ok();
        if let Some(index) = current
            .as_ref()
            .and_then(|current| sessions.iter().position(|s| same_object(s, current)))
        {
            return sessions.into_iter().nth(index);
        }
        let current_id = current
            .and_then(|session| session.SourceAppUserModelId().ok())
            .map(|id| id.to_string());
        let chosen = choose_session(current_id.as_deref(), &candidates)?.to_owned();
        let index = candidates.iter().position(|c| c.id == chosen)?;
        sessions.into_iter().nth(index)
    }

    /// Reads the media properties, waiting at most [`PROPERTIES_WAIT`] (a Completed handler signals a private
    /// channel; nothing polls). `None` on timeout or failure.
    fn fetch_properties(session: &Session) -> Option<Properties> {
        let operation = session.TryGetMediaPropertiesAsync().ok()?;
        let (done, finished) = mpsc::channel();
        operation
            .SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
                let _ = done.send(());
                Ok(())
            }))
            .ok()?;
        if finished.recv_timeout(PROPERTIES_WAIT).is_err() {
            if let Ok(info) = operation.cast::<IAsyncInfo>() {
                let _ = info.Cancel();
            }
            return None;
        }
        operation.GetResults().ok()
    }

    /// The session as the top bar shows it. When the properties read times out the previous text for the same
    /// app is kept (art included).
    fn build(
        session: &Session,
        last: Option<&MediaSession>,
        art: &mut ArtState,
    ) -> Option<MediaSession> {
        let app_id = session.SourceAppUserModelId().ok()?.to_string();
        let app_name = sanitize_text(&display_app_name(&app_id), MAX_TEXT_CHARS);
        let info = session.GetPlaybackInfo().ok()?;
        let controls = info.Controls().ok()?;
        let text = |value: windows::core::Result<windows::core::HSTRING>| {
            value
                .map(|text| sanitize_text(&text.to_string(), MAX_TEXT_CHARS))
                .unwrap_or_default()
        };
        let app_icon_url = app_icon_url(&app_id);
        let kept = last.filter(|last| last.app_name == app_name);
        // One budget covers the properties read and the art decode (the icon wait above is separate and cached).
        let started = Instant::now();
        let (title, artist, album, art_url, art_palette) = match fetch_properties(session) {
            Some(properties) => {
                let album = text(properties.AlbumTitle());
                let (title, artist) = (text(properties.Title()), text(properties.Artist()));
                let key = track_key(&app_id, &title, &artist, Some(&album));
                let left = REFRESH_BUDGET.saturating_sub(started.elapsed());
                let (art_url, art_palette) = art_fields(art, key, &properties, left);
                (
                    title,
                    artist,
                    (!album.is_empty()).then_some(album),
                    art_url,
                    art_palette,
                )
            }
            None => kept
                .map(|last| {
                    (
                        last.title.clone(),
                        last.artist.clone(),
                        last.album.clone(),
                        last.art_url.clone(),
                        last.art_palette.clone(),
                    )
                })
                .unwrap_or_default(),
        };
        Some(MediaSession {
            app_name,
            app_icon_url,
            art_url,
            art_palette,
            title,
            artist,
            album,
            status: status_from_raw(info.PlaybackStatus().map_or(-1, |status| status.0)),
            can_play_pause: controls.IsPlayPauseToggleEnabled().unwrap_or(false),
            can_next: controls.IsNextEnabled().unwrap_or(false),
            can_previous: controls.IsPreviousEnabled().unwrap_or(false),
        })
    }

    /// Issues the request without waiting for the app: the resulting `PlaybackInfoChanged` updates the snapshot.
    fn control(session: Option<&Session>, action: MediaAction) -> Result<(), ControlError> {
        let session = session.ok_or(ControlError::Unavailable)?;
        let controls = session
            .GetPlaybackInfo()
            .and_then(|info| info.Controls())
            .map_err(|_| ControlError::Unavailable)?;
        let enabled = match action {
            MediaAction::PlayPause => controls.IsPlayPauseToggleEnabled(),
            MediaAction::Next => controls.IsNextEnabled(),
            MediaAction::Previous => controls.IsPreviousEnabled(),
        }
        .unwrap_or(false);
        if !enabled {
            return Err(ControlError::Unavailable);
        }
        match action {
            MediaAction::PlayPause => session.TryTogglePlayPauseAsync().map(drop),
            MediaAction::Next => session.TrySkipNextAsync().map(drop),
            MediaAction::Previous => session.TrySkipPreviousAsync().map(drop),
        }
        .map_err(|_| ControlError::Failed)
    }
}

#[cfg(not(target_os = "windows"))]
mod platform {
    use super::Worker;

    /// No system media session off Windows: the worker ends at once and the snapshot stays empty.
    pub(super) fn run(_worker: Worker) {}
}

#[cfg(test)]
mod tests {
    use super::model::MediaStatus;
    use super::*;
    use crate::ipc::IpcErrorCode;

    /// The lifecycle statics are process-wide: tests take turns.
    static SERIAL: Mutex<()> = Mutex::new(());
    static DONE: Mutex<Option<Sender<()>>> = Mutex::new(None);

    fn sample() -> MediaSession {
        MediaSession {
            app_name: "Spotify".into(),
            app_icon_url: String::new(),
            art_url: String::new(),
            art_palette: None,
            title: "Song".into(),
            artist: "Artist".into(),
            album: None,
            status: MediaStatus::Playing,
            can_play_pause: true,
            can_next: true,
            can_previous: true,
        }
    }

    fn quiet() -> Notify {
        Arc::new(|| {})
    }

    fn finished() {
        if let Some(done) = DONE.lock_or_recover().as_ref() {
            let _ = done.send(());
        }
    }

    /// Answers every control request.
    fn echo_run(worker: Worker) {
        while let Ok(message) = worker.rx.recv() {
            match message {
                Msg::Stop => break,
                Msg::Control(_, reply) => {
                    let _ = reply.send(Ok(()));
                }
                Msg::Refresh => {}
            }
        }
    }

    /// Never answers (keeps the reply senders alive until it is stopped).
    fn silent_run(worker: Worker) {
        let mut held = Vec::new();
        while let Ok(message) = worker.rx.recv() {
            match message {
                Msg::Stop => break,
                Msg::Control(_, reply) => held.push(reply),
                Msg::Refresh => {}
            }
        }
    }

    /// Drops the reply channel without answering.
    fn dropping_run(worker: Worker) {
        while let Ok(message) = worker.rx.recv() {
            if matches!(message, Msg::Stop) {
                break;
            }
        }
    }

    /// Publishes a session at once and again after it was told to stop (a late write).
    fn publishing_run(worker: Worker) {
        worker.publish(Some(sample()));
        while let Ok(message) = worker.rx.recv() {
            if matches!(message, Msg::Stop) {
                break;
            }
        }
        let mut late = sample();
        late.title = "Late".into();
        worker.publish(Some(late));
        finished();
    }

    #[test]
    fn gather_coalesces_refreshes_and_keeps_controls_and_stop() {
        let (tx, rx) = mpsc::channel();
        let (reply, _answers) = mpsc::channel();
        for message in [
            Msg::Refresh,
            Msg::Refresh,
            Msg::Control(MediaAction::Next, reply.clone()),
            Msg::Refresh,
            Msg::Control(MediaAction::Previous, reply),
            Msg::Stop,
            Msg::Refresh,
        ] {
            tx.send(message).unwrap();
        }
        let first = rx.recv().unwrap();
        let pending = gather(&rx, first);
        assert!(pending.refresh && pending.stop);
        let actions: Vec<_> = pending.controls.iter().map(|(a, _)| *a).collect();
        assert_eq!(actions, [MediaAction::Next, MediaAction::Previous]);
        assert!(rx.try_recv().is_ok(), "nothing after Stop is consumed");
    }

    #[test]
    fn gather_without_stop_drains_to_empty_and_never_blocks() {
        let (tx, rx) = mpsc::channel();
        tx.send(Msg::Refresh).unwrap();
        tx.send(Msg::Refresh).unwrap();
        let first = rx.recv().unwrap();
        let pending = gather(&rx, first);
        assert!(pending.refresh && !pending.stop && pending.controls.is_empty());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn start_is_idempotent_and_stop_allows_a_restart() {
        let _turn = SERIAL.lock_or_recover();
        assert!(start_with(echo_run, quiet()));
        assert!(!start_with(echo_run, quiet()), "second start is a no-op");
        stop();
        assert!(
            start_with(echo_run, quiet()),
            "stop then start spawns again"
        );
        assert!(request_control_within(MediaAction::Next, CONTROL_WAIT).is_ok());
        stop();
    }

    #[test]
    fn control_without_a_worker_or_after_stop_is_unavailable() {
        let _turn = SERIAL.lock_or_recover();
        stop();
        let error = request_control_within(MediaAction::PlayPause, CONTROL_WAIT).unwrap_err();
        assert_eq!(error.code, IpcErrorCode::Unavailable);
        assert!(start_with(echo_run, quiet()));
        stop();
        let error = request_control_within(MediaAction::PlayPause, CONTROL_WAIT).unwrap_err();
        assert_eq!(error.code, IpcErrorCode::Unavailable);
    }

    #[test]
    fn a_worker_that_never_replies_times_out() {
        let _turn = SERIAL.lock_or_recover();
        assert!(start_with(silent_run, quiet()));
        let error =
            request_control_within(MediaAction::Previous, Duration::from_millis(50)).unwrap_err();
        assert_eq!(error.code, IpcErrorCode::Timeout);
        stop();
    }

    #[test]
    fn a_dropped_reply_is_unavailable_not_a_timeout() {
        let _turn = SERIAL.lock_or_recover();
        assert!(start_with(dropping_run, quiet()));
        let error = request_control_within(MediaAction::Next, Duration::from_secs(5)).unwrap_err();
        assert_eq!(error.code, IpcErrorCode::Unavailable);
        stop();
    }

    #[test]
    fn a_late_publish_from_a_stopped_generation_is_ignored() {
        let _turn = SERIAL.lock_or_recover();
        let (note, noted) = mpsc::channel::<()>();
        let (done, exited) = mpsc::channel::<()>();
        *DONE.lock_or_recover() = Some(done);
        let notify: Notify = Arc::new(move || {
            let _ = note.send(());
        });
        assert!(start_with(publishing_run, notify));
        noted
            .recv_timeout(Duration::from_secs(5))
            .expect("first publish notifies");
        assert_eq!(snapshot().session, Some(sample()));
        stop();
        exited
            .recv_timeout(Duration::from_secs(5))
            .expect("old worker ended");
        assert_eq!(
            snapshot().session,
            None,
            "the stopped worker's late write is dropped"
        );
        assert!(noted.try_recv().is_err(), "and it does not notify");
        *DONE.lock_or_recover() = None;
    }

    #[test]
    fn a_stale_exit_does_not_clear_the_current_worker_or_session() {
        let _turn = SERIAL.lock_or_recover();
        let (note, noted) = mpsc::channel::<()>();
        let notify: Notify = Arc::new(move || {
            let _ = note.send(());
        });
        assert!(start_with(publishing_run, notify));
        noted
            .recv_timeout(Duration::from_secs(5))
            .expect("publish notifies");
        let current = LATEST.lock_or_recover().generation;
        end_of_run(current - 1);
        assert_eq!(snapshot().session, Some(sample()));
        assert!(WORKER.lock_or_recover().is_some());
        stop();
    }

    #[test]
    fn a_worker_that_ends_by_itself_frees_the_slot_for_the_next_subscribe() {
        let _turn = SERIAL.lock_or_recover();
        stop();
        fn returns_at_once(_worker: Worker) {}
        assert!(start_with(returns_at_once, quiet()));
        // The slot clears when the body returns; a restart succeeds as soon as it has.
        let mut restarted = false;
        for _ in 0..1_000_000 {
            if start_with(echo_run, quiet()) {
                restarted = true;
                break;
            }
            std::thread::yield_now();
        }
        assert!(restarted, "a dead mailbox must not block the next start");
        stop();
    }
}
