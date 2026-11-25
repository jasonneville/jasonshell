//! Pure backdrop decision. `std` only: no Tauri, no Win32, no clock.
//!
//! Which system backdrop (if any) sits behind a panel is a function of the OS build, the
//! user's preference and a few environment facts. Everything that must force an opaque
//! window beats every preference. See `item6-contract.md` section B and Revision 2.

/// First Windows build with `DWMWA_SYSTEMBACKDROP_TYPE` that is stable (Windows 11 22H2).
pub const BUILD_SYSTEM_BACKDROP: u32 = 22621;
/// First build with `SetWindowCompositionAttribute` acrylic behind (Windows 10 1809).
pub const BUILD_BLUR_FALLBACK: u32 = 17763;
/// Windows 11 21H2: the blur fallback exists but is never automatic.
pub const BUILD_WIN11_21H2: u32 = 22000;

/// The Windows 10 blur path cannot report failure (`SetWindowCompositionAttribute` is an
/// undocumented API that returns success regardless), so it is never chosen automatically.
/// Flip only after a human visual check on a Windows 10 machine.
pub const WIN10_BLUR_AUTO: bool = false;

/// The nine panels that may sit on a backdrop. Bars, menus, the speech indicator, the
/// gallery/preview thumbnails, the terminal and the Stack are content surfaces: always opaque.
pub const ELIGIBLE_LABELS: &[&str] = &[
    "search-panel",
    "audio-panel",
    "calendar-panel",
    "tray-panel",
    "quick-launch-panel",
    "speech-history-panel",
    "command-panel",
    "settings-panel",
    "process-manager",
];

/// Popups get the short-lived Acrylic; the long-lived windows get Mica.
const MICA_LABELS: &[&str] = &["settings-panel", "command-panel", "process-manager"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    Opaque,
    Acrylic,
    Mica,
    BlurFallback,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preference {
    Auto,
    On,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Env {
    pub build: u32,
    /// The OS transparency-effects setting, and not the user's reduce-transparency preference.
    pub transparency_effects: bool,
    pub high_contrast: bool,
    pub battery_saver: bool,
    pub remote_session: bool,
    pub preference: Preference,
    /// An apply for this window failed since the last environment change.
    pub effect_failed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    None,
    Apply(Backdrop),
    Clear,
}

fn forced_opaque(env: &Env) -> bool {
    env.high_contrast
        || !env.transparency_effects
        || env.battery_saver
        || env.remote_session
        || env.effect_failed
        || env.preference == Preference::Off
}

/// The backdrop `label` should have under `env`.
pub fn backdrop_for(label: &str, env: &Env) -> Backdrop {
    if !ELIGIBLE_LABELS.contains(&label) || forced_opaque(env) {
        return Backdrop::Opaque;
    }
    if env.build >= BUILD_SYSTEM_BACKDROP {
        return if MICA_LABELS.contains(&label) {
            Backdrop::Mica
        } else {
            Backdrop::Acrylic
        };
    }
    let blur = match env.preference {
        Preference::On => env.build >= BUILD_BLUR_FALLBACK,
        Preference::Auto => {
            WIN10_BLUR_AUTO && env.build >= BUILD_BLUR_FALLBACK && env.build < BUILD_WIN11_21H2
        }
        Preference::Off => false,
    };
    if blur {
        Backdrop::BlurFallback
    } else {
        Backdrop::Opaque
    }
}

/// The popup choice: what the environment allows before a window label narrows it.
#[allow(dead_code)] // pinned by the policy tests; production decides per label
pub fn decide(env: &Env) -> Backdrop {
    backdrop_for("audio-panel", env)
}

/// An eligible window is built transparent-capable only when the decision at creation allows a
/// backdrop; every other window keeps its existing build.
#[allow(dead_code)] // pinned by the policy tests; the builders read the decision itself
pub fn builds_transparent(label: &str, env: &Env) -> bool {
    backdrop_for(label, env) != Backdrop::Opaque
}

/// Opaque -> backdrop needs a transparent-capable window. Backdrop -> Opaque only clears.
pub fn rebuild_needed(applied: Backdrop, desired: Backdrop, built_transparent: bool) -> bool {
    applied == Backdrop::Opaque && desired != Backdrop::Opaque && !built_transparent
}

pub fn transition(applied: Backdrop, desired: Backdrop) -> Step {
    if applied == desired {
        Step::None
    } else if desired == Backdrop::Opaque {
        Step::Clear
    } else {
        Step::Apply(desired)
    }
}

/// Why a window is opaque, for the Settings status line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpaqueReason {
    UserOff,
    OsUnsupported,
    TransparencyOff,
    HighContrast,
    BatterySaver,
    RemoteSession,
    EffectFailed,
}

/// The first applicable reason a window under `env` has no backdrop; `None` when it has one.
pub fn opaque_reason(label: &str, env: &Env) -> Option<OpaqueReason> {
    if backdrop_for(label, env) != Backdrop::Opaque {
        return None;
    }
    Some(if env.preference == Preference::Off {
        OpaqueReason::UserOff
    } else if env.high_contrast {
        OpaqueReason::HighContrast
    } else if !env.transparency_effects {
        OpaqueReason::TransparencyOff
    } else if env.battery_saver {
        OpaqueReason::BatterySaver
    } else if env.remote_session {
        OpaqueReason::RemoteSession
    } else if env.effect_failed {
        OpaqueReason::EffectFailed
    } else {
        OpaqueReason::OsUnsupported
    })
}
