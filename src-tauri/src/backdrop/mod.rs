//! System backdrops (Mica, Acrylic, the Windows 10 blur fallback) behind the nine panels.
//!
//! `policy.rs` is the pure decision. This file owns the facts it is fed (OS build, transparency,
//! high contrast, battery saver, remote session, the saved preference and theme mode), the per-window
//! state, the Win32 calls and one parked worker that re-evaluates when the environment changes.
//!
//! # Creation
//!
//! A window is built transparent-capable only when the decision at creation is not Opaque
//! ([`decision_for`]), so an opaque window is built exactly as it always was (opaque background colour
//! from the saved theme, no white flash). A backdrop window starts with a transparent background and the
//! effect is applied before its first show ([`window_created`]); if that fails the effect is cleared,
//! the opaque colour restored and `effect_failed` recorded until the next environment change.
//!
//! # Live changes
//!
//! No polling. The lifecycle window pokes [`environment_changed`] (a lock-free flag and an unpark) on
//! settings, high-contrast, power, session and display messages; the saved preferences poke it through
//! [`preferences_changed`]. The worker coalesces pokes, re-reads the facts and, per live window, applies
//! or clears on the UI thread. Backdrop -> Opaque is always live. Opaque -> backdrop on a window that was
//! built opaque cannot be done live: a stateless flyout is marked stale and rebuilt on its next open;
//! a window that holds state (Settings, Quick Commands, the process manager) and the eager search panel
//! are never rebuilt, so they report `appliesAfterRestart` until the shell restarts.
//!
//! # Dark mode
//!
//! The tint's contrast gate assumes the backdrop follows the theme mode, so `DWMWA_USE_IMMERSIVE_DARK_MODE`
//! is set from the saved theme before any effect. If that call fails the window stays opaque.
//!
//! # Locks
//!
//! One mutex guards the state. It is never held across a window call or an emit.

pub(crate) mod policy;

use crate::contracts::events::BACKDROP_CHANGED;
use crate::ipc::IpcError;
use crate::shell_windows::PanelBackdrop;
pub(crate) use policy::Backdrop;
use policy::{OpaqueReason, Preference};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex, MutexGuard, OnceLock,
    },
    thread::Thread,
    time::Duration,
};
use tauri::{AppHandle, Manager, Runtime, WebviewWindow};

/// How long the environment must be quiet before it is re-read (settings changes arrive in bursts).
const QUIET_PERIOD: Duration = Duration::from_millis(150);

/// Everything the decision needs from outside the process.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Facts {
    pub build: u32,
    /// The OS "transparency effects" setting.
    pub transparency_effects: bool,
    pub high_contrast: bool,
    pub battery_saver: bool,
    pub remote_session: bool,
    pub preference: Preference,
    /// The user's reduce-transparency preference: the effect is cleared, not just tinted opaque.
    pub reduced_transparency: bool,
    /// The saved theme is dark.
    pub dark: bool,
    /// Surface colour of the saved theme, for the opaque background of a window that lost its effect.
    pub surface: Option<[u8; 3]>,
}

/// Reads the facts. The shell's reads the OS and the saved UI state; a harness supplies its own.
pub(crate) type Source = Box<dyn Fn() -> Facts + Send + Sync + 'static>;

struct Live {
    applied: Backdrop,
    built_transparent: bool,
    /// Needs a transparent-capable window it was not built as; a stateless flyout is rebuilt on open.
    stale: bool,
    /// The dark flag the applied effect was set with.
    dark: bool,
}

struct Inner {
    facts: Facts,
    failed: BTreeSet<&'static str>,
    windows: BTreeMap<&'static str, Live>,
}

struct Shared<R: Runtime> {
    inner: Mutex<Inner>,
    source: Source,
    exiting: AtomicBool,
    app: AppHandle<R>,
}

struct Backdrops<R: Runtime>(Arc<Shared<R>>);

/// Set by [`environment_changed`], consumed by the worker.
static DIRTY: AtomicBool = AtomicBool::new(false);
static WORKER: OnceLock<Thread> = OnceLock::new();

impl Inner {
    fn env(&self, label: &str) -> policy::Env {
        let facts = &self.facts;
        policy::Env {
            build: facts.build,
            transparency_effects: facts.transparency_effects && !facts.reduced_transparency,
            high_contrast: facts.high_contrast,
            battery_saver: facts.battery_saver,
            remote_session: facts.remote_session,
            preference: facts.preference,
            effect_failed: self.failed.contains(label),
        }
    }

    fn desired(&self, label: &str) -> Backdrop {
        policy::backdrop_for(label, &self.env(label))
    }
}

impl<R: Runtime> Shared<R> {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A poisoned lock only means a panic elsewhere; every transition leaves the state consistent.
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

fn shared<R: Runtime>(app: &AppHandle<R>) -> Option<Arc<Shared<R>>> {
    app.try_state::<Backdrops<R>>().map(|state| state.0.clone())
}

fn eligible(label: &str) -> Option<&'static str> {
    policy::ELIGIBLE_LABELS
        .iter()
        .copied()
        .find(|known| *known == label)
}

/// Registers the module and starts its parked worker. Called once from setup, before any panel is built.
pub(crate) fn install<R: Runtime>(app: &AppHandle<R>, source: Source) -> Result<(), String> {
    let facts = source();
    let shared = Arc::new(Shared {
        inner: Mutex::new(Inner {
            facts,
            failed: BTreeSet::new(),
            windows: BTreeMap::new(),
        }),
        source,
        exiting: AtomicBool::new(false),
        app: app.clone(),
    });
    let worker_shared = shared.clone();
    let worker = std::thread::Builder::new()
        .name("jasonshell-backdrop-worker".into())
        .spawn(move || worker_loop(&worker_shared))
        .map_err(|error| format!("backdrop worker could not start: {error}"))?;
    let _ = WORKER.set(worker.thread().clone());
    if !app.manage(Backdrops(shared)) {
        return Err("backdrop module is already installed".into());
    }
    Ok(())
}

/// The effect `label` should be built with. Opaque when the module is not installed.
pub(crate) fn decision_for<R: Runtime>(app: &AppHandle<R>, label: &str) -> Backdrop {
    shared(app).map_or(Backdrop::Opaque, |shared| shared.lock().desired(label))
}

/// How a window is built for `effect`: transparent-capable when it gets a backdrop, and told so.
pub(crate) fn panel_build(effect: Backdrop) -> PanelBackdrop {
    PanelBackdrop {
        transparent: effect != Backdrop::Opaque,
        init_script: init_script(effect),
    }
}

/// The initialization script that tells the renderer its window was built with a backdrop.
fn init_script(effect: Backdrop) -> Option<String> {
    let name = match effect {
        Backdrop::Opaque => return None,
        Backdrop::Acrylic => "acrylic",
        Backdrop::Mica => "mica",
        Backdrop::BlurFallback => "blurFallback",
    };
    Some(format!("globalThis.__JASONSHELL_BACKDROP__ = '{name}';"))
}

/// A window of an eligible label was just built (UI thread, hidden). `built` is the decision it was built
/// with. Applies the effect before the first show.
pub(crate) fn window_created<R: Runtime>(window: &WebviewWindow<R>, built: Backdrop) {
    let app = window.app_handle();
    let (Some(shared), Some(label)) = (shared(app), eligible(window.label())) else {
        return;
    };
    let built_transparent = built != Backdrop::Opaque;
    let (desired, dark) = {
        let mut inner = shared.lock();
        let desired = inner.desired(label);
        let stale = !built_transparent
            && policy::rebuild_needed(Backdrop::Opaque, desired, false)
            && crate::lazy_windows::can_rebuild(label);
        let dark = inner.facts.dark;
        inner.windows.insert(
            label,
            Live {
                applied: Backdrop::Opaque,
                built_transparent,
                stale,
                dark,
            },
        );
        (desired, dark)
    };
    if !built_transparent {
        return;
    }
    // Built transparent-capable: it gets the effect, or (when the environment turned against it between
    // the decision and now) the opaque surface, never a clear window.
    let op = match desired {
        Backdrop::Opaque => Op::Clear(Backdrop::Opaque),
        effect => Op::Apply(effect),
    };
    run_ops(&shared, vec![(label, op)], dark, false);
}

/// The window of `label` is gone: its state goes with it.
pub(crate) fn window_destroyed<R: Runtime>(app: &AppHandle<R>, label: &str) {
    if let Some(shared) = shared(app) {
        shared.lock().windows.remove(label);
    }
}

/// True when `label` is a stateless flyout that was built opaque and now wants a backdrop: rebuild it
/// on its next open.
pub(crate) fn is_stale<R: Runtime>(app: &AppHandle<R>, label: &str) -> bool {
    shared(app).is_some_and(|shared| {
        shared
            .lock()
            .windows
            .get(label)
            .is_some_and(|live| live.stale)
    })
}

/// Graceful exit: the worker stops.
pub(crate) fn begin_exit<R: Runtime>(app: &AppHandle<R>) {
    if let Some(shared) = shared(app) {
        shared.exiting.store(true, Ordering::Release);
    }
    wake();
}

// ------------------------------------------------------------------ re-evaluation

fn wake() {
    if let Some(worker) = WORKER.get() {
        worker.unpark();
    }
}

/// An OS fact may have changed (settings, high contrast, power, session, display). Lock-free: it is
/// called from the lifecycle window procedure.
pub(crate) fn environment_changed() {
    DIRTY.store(true, Ordering::Release);
    wake();
}

/// The saved preferences or theme changed.
pub(crate) fn preferences_changed() {
    environment_changed();
}

fn worker_loop<R: Runtime>(shared: &Arc<Shared<R>>) {
    loop {
        while !DIRTY.load(Ordering::Acquire) {
            if shared.exiting.load(Ordering::Acquire) {
                return;
            }
            std::thread::park();
        }
        // Coalesce a burst: wait until nothing poked for a quiet period.
        loop {
            DIRTY.store(false, Ordering::Release);
            std::thread::park_timeout(QUIET_PERIOD);
            if shared.exiting.load(Ordering::Acquire) {
                return;
            }
            if !DIRTY.load(Ordering::Acquire) {
                break;
            }
        }
        reevaluate(shared);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Apply(Backdrop),
    /// Remove what this effect put behind the window.
    Clear(Backdrop),
}

/// Re-reads the facts and moves every live window to what the decision now says.
fn reevaluate<R: Runtime>(shared: &Arc<Shared<R>>) {
    let facts = (shared.source)();
    let (ops, dark) = {
        let mut inner = shared.lock();
        if inner.facts == facts {
            // Every saved-state commit pokes the worker (a search-usage write included): nothing the
            // decision reads changed, so nothing moves and a recorded failure is not retried.
            return;
        }
        inner.facts = facts;
        // An environment change is a new chance for an effect that failed.
        inner.failed.clear();
        let mut ops = Vec::new();
        let labels: Vec<&'static str> = inner.windows.keys().copied().collect();
        for label in labels {
            let desired = inner.desired(label);
            let dark = inner.facts.dark;
            let Some(live) = inner.windows.get_mut(label) else {
                continue;
            };
            if policy::rebuild_needed(live.applied, desired, live.built_transparent) {
                live.stale = crate::lazy_windows::can_rebuild(label);
                continue;
            }
            live.stale = false;
            match policy::transition(live.applied, desired) {
                policy::Step::Apply(kind) => ops.push((label, Op::Apply(kind))),
                policy::Step::Clear => ops.push((label, Op::Clear(live.applied))),
                // The effect follows the theme mode: a mode change re-applies it.
                policy::Step::None if live.applied != Backdrop::Opaque && live.dark != dark => {
                    ops.push((label, Op::Apply(live.applied)));
                }
                policy::Step::None => {}
            }
        }
        (ops, inner.facts.dark)
    };
    if ops.is_empty() {
        return;
    }
    let ui = shared.clone();
    // The effect calls belong on the UI thread. A refused dispatch (loop gone) means the process ends.
    let _ = shared
        .app
        .run_on_main_thread(move || run_ops(&ui, ops, dark, true));
}

/// UI thread. Applies or clears each window, records the result and tells the window.
fn run_ops<R: Runtime>(
    shared: &Arc<Shared<R>>,
    ops: Vec<(&'static str, Op)>,
    dark: bool,
    announce: bool,
) {
    for (label, op) in ops {
        let Some(window) = shared.app.get_webview_window(label) else {
            continue; // destroyed meanwhile: its state went with it
        };
        let surface = shared.lock().facts.surface;
        let applied = match op {
            Op::Apply(kind) => match native::apply(&window, kind, dark) {
                Ok(()) => kind,
                Err(error) => {
                    tracing::warn!(label, %error, "panel backdrop failed; the window stays opaque");
                    shared.lock().failed.insert(label);
                    native::clear(&window, kind, surface);
                    Backdrop::Opaque
                }
            },
            Op::Clear(was) => {
                native::clear(&window, was, surface);
                Backdrop::Opaque
            }
        };
        let changed = {
            let mut inner = shared.lock();
            inner.windows.get_mut(label).is_some_and(|live| {
                let changed = live.applied != applied;
                live.applied = applied;
                live.dark = dark;
                changed
            })
        };
        if announce && changed {
            let _ = crate::ipc::emit::to_label(
                &shared.app,
                label,
                BACKDROP_CHANGED,
                ChangedPayload {
                    active: applied.into(),
                },
            );
        }
    }
}

// ------------------------------------------------------------------ status

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum BackdropActive {
    Acrylic,
    Mica,
    BlurFallback,
    Opaque,
}

impl From<Backdrop> for BackdropActive {
    fn from(backdrop: Backdrop) -> Self {
        match backdrop {
            Backdrop::Opaque => Self::Opaque,
            Backdrop::Acrylic => Self::Acrylic,
            Backdrop::Mica => Self::Mica,
            Backdrop::BlurFallback => Self::BlurFallback,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum BackdropReason {
    UserOff,
    OsUnsupported,
    TransparencyOff,
    HighContrast,
    BatterySaver,
    RemoteSession,
    EffectFailed,
}

impl From<OpaqueReason> for BackdropReason {
    fn from(reason: OpaqueReason) -> Self {
        match reason {
            OpaqueReason::UserOff => Self::UserOff,
            OpaqueReason::OsUnsupported => Self::OsUnsupported,
            OpaqueReason::TransparencyOff => Self::TransparencyOff,
            OpaqueReason::HighContrast => Self::HighContrast,
            OpaqueReason::BatterySaver => Self::BatterySaver,
            OpaqueReason::RemoteSession => Self::RemoteSession,
            OpaqueReason::EffectFailed => Self::EffectFailed,
        }
    }
}

/// The calling window's own effect, as applied right now.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct BackdropStatus {
    pub active: BackdropActive,
    /// Why the window is opaque; null while it has an effect or only waits for a rebuild.
    pub reason: Option<BackdropReason>,
    /// The environment now allows a backdrop but this window was built opaque and holds state that a
    /// rebuild would lose (or is the eager search panel): it applies after the shell restarts.
    pub applies_after_restart: bool,
}

#[derive(Clone, Serialize)]
struct ChangedPayload {
    active: BackdropActive,
}

fn status_of<R: Runtime>(app: &AppHandle<R>, label: &str) -> BackdropStatus {
    let opaque = BackdropStatus {
        active: BackdropActive::Opaque,
        reason: None,
        applies_after_restart: false,
    };
    let (Some(shared), Some(label)) = (shared(app), eligible(label)) else {
        return opaque;
    };
    let inner = shared.lock();
    let applied = inner
        .windows
        .get(label)
        .map_or(Backdrop::Opaque, |live| live.applied);
    let desired = inner.desired(label);
    if applied != Backdrop::Opaque {
        return BackdropStatus {
            active: applied.into(),
            ..opaque
        };
    }
    if desired == Backdrop::Opaque {
        return BackdropStatus {
            reason: policy::opaque_reason(label, &inner.env(label)).map(Into::into),
            ..opaque
        };
    }
    // The environment allows an effect this opaque window does not have.
    let built_opaque = inner
        .windows
        .get(label)
        .is_some_and(|live| !live.built_transparent);
    BackdropStatus {
        applies_after_restart: built_opaque && !crate::lazy_windows::can_rebuild(label),
        ..opaque
    }
}

/// The calling panel's own backdrop. Window-scoped: each of the nine panels reads only itself.
#[tauri::command]
#[specta::specta]
pub fn get_backdrop_status(window: tauri::WebviewWindow) -> Result<BackdropStatus, IpcError> {
    crate::ipc::policy::authorize(&window, "get_backdrop_status")?;
    Ok(status_of(window.app_handle(), window.label()))
}

// ------------------------------------------------------------------ the shell's facts

/// The shell's facts: the OS and the saved UI state. UI state is read through the store's cache or one
/// small file read; nothing here talks to a window.
#[cfg(windows)]
pub(crate) fn shell_source(app: AppHandle) -> Source {
    Box::new(move || {
        let system = native::system_facts();
        let (preference, reduced_transparency, dark, surface) = saved_appearance(&app);
        Facts {
            build: system.build,
            transparency_effects: system.transparency_effects,
            high_contrast: system.high_contrast,
            battery_saver: system.battery_saver,
            remote_session: system.remote_session,
            preference,
            reduced_transparency,
            dark,
            surface,
        }
    })
}

#[cfg(windows)]
fn saved_appearance(app: &AppHandle) -> (Preference, bool, bool, Option<[u8; 3]>) {
    use crate::ui_state::{store_for_app, UiStateSectionName};
    let Ok(store) = store_for_app(app) else {
        return (Preference::Auto, false, true, None);
    };
    let preferences = store
        .section(UiStateSectionName::Preferences)
        .ok()
        .and_then(|section| section.value);
    let preference = match preferences
        .as_ref()
        .and_then(|value| value.get("backdrop"))
        .and_then(serde_json::Value::as_str)
    {
        Some("on") => Preference::On,
        Some("off") => Preference::Off,
        _ => Preference::Auto,
    };
    let reduced = preferences
        .as_ref()
        .and_then(|value| value.get("reducedTransparency"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let light = store
        .section(UiStateSectionName::Themes)
        .ok()
        .and_then(|section| section.value)
        .is_some_and(|themes| crate::ui_state::selected_theme_is_light(&themes));
    (
        preference,
        reduced,
        !light,
        // A window that loses its effect must never be left clear: with no saved theme it takes the
        // default surface of the mode.
        Some(
            crate::ui_state::initial_surface_color(app)
                .unwrap_or_else(|| crate::ui_state::mode_surface_color(light)),
        ),
    )
}

#[cfg(windows)]
pub(crate) use native::{message_affects_backdrop, PowerSettingNotification};

mod native;
