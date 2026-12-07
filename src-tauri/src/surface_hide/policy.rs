//! Pure closing-motion state machine. `std` only: no Tauri, no clock, no threads, no locks.
//!
//! A dismissal of a participating panel is two steps: the renderer plays a short exit and
//! acknowledges it, then native hides the window. This machine decides, per label, whether a
//! hide request closes with motion (`Closing`, one nonce, one deadline) or hides now, and
//! answers the acknowledgement, the timeout and the exit with exactly one verdict per closing.
//!
//! Rules (each is pinned by `tests/surface_hide_policy.rs`):
//! * only dismissals ([`Reason::is_animated`]) of participants with motion allowed animate;
//!   everything else hides now and retires a closing of that label (a late ack is stale);
//! * a request joins an existing closing and never extends its deadline;
//! * an ack commits only for the label's current nonce, once; a timeout commits once at the
//!   deadline; a cancelled closing never commits;
//! * nonces are nonzero, unique across labels and never reused;
//! * after [`Machine::begin_exit`] every request hides now.

/// Nonzero, unique across labels, never reused inside one machine.
pub type Nonce = u64;
/// Caller-supplied monotonic milliseconds.
pub type Millis = u64;

/// Longest exit motion the renderer may play.
pub const EXIT_MOTION_MAX_MS: u64 = 140;
/// Native hides this long after the closing began even without an acknowledgement.
pub const ACK_TIMEOUT_MS: u64 = 180;

/// The panels that play an exit before their native hide.
pub const PARTICIPANTS: &[&str] = &[
    "search-panel",
    "audio-panel",
    "calendar-panel",
    "notification-center",
    "island-panel",
    "tray-panel",
    "quick-launch-panel",
    "speech-history-panel",
    "command-panel",
    "settings-panel",
    "process-manager",
];

/// Surfaces whose hide is always immediate, with the reason (the contract's list). Pinned by the
/// partition tests; [`participant`] is what production consults.
#[allow(dead_code)]
pub const NEVER_ANIMATED: &[&str] = &[
    // AppBars, not dismissible panels.
    "top-bar",
    "bottom-bar",
    // Menus vanish at once; the overlay is reused for the next menu.
    "context-menu-overlay",
    // Ordered by the speech state machine at millisecond latency.
    "speech-indicator",
    // Click-through hover card, no exit motion.
    "network-card",
    // DWM thumbnails are released on hide; the preview is hover-latency.
    "task-gallery",
    "task-preview",
    // The dirty-guard refusal flow needs a synchronous result.
    "stack-popup",
    // Live content host: session lifetime and synchronous toggles.
    "terminal-panel",
];

/// Why a window is being hidden. Only the first four are user dismissals and may animate; the rest are
/// the paths that need a synchronous hide. Graceful exit commits through `begin_exit` and needs no
/// reason. `Escape` is the renderer's own key, which native cannot tell from the close button, so it is
/// only the wire name of a dismissal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Reason {
    Escape,
    CloseButton,
    ToggleOff,
    FocusLoss,
    SnippingCapture,
    SessionLock,
    Relayout,
    Activation,
    SynchronousContract,
}

impl Reason {
    #[allow(dead_code)] // enumerated by the policy tests
    pub const ALL: &'static [Reason] = &[
        Reason::Escape,
        Reason::CloseButton,
        Reason::ToggleOff,
        Reason::FocusLoss,
        Reason::SnippingCapture,
        Reason::SessionLock,
        Reason::Relayout,
        Reason::Activation,
        Reason::SynchronousContract,
    ];

    pub const fn is_animated(self) -> bool {
        matches!(
            self,
            Reason::Escape | Reason::CloseButton | Reason::ToggleOff | Reason::FocusLoss
        )
    }

    /// The `reason` field of the closing event; only animated reasons are ever sent.
    pub const fn wire(self) -> Option<&'static str> {
        match self {
            Reason::Escape => Some("escape"),
            Reason::CloseButton => Some("closeButton"),
            Reason::ToggleOff => Some("toggleOff"),
            Reason::FocusLoss => Some("focusLoss"),
            _ => None,
        }
    }
}

/// What the caller knows about the window right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ctx {
    /// The native window is shown.
    pub visible: bool,
    /// The renderer can play an exit: OS client-area animation is on and the surface is ready.
    pub motion_allowed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HideStep {
    /// Hide natively now (any closing of the label is retired).
    HideNow,
    /// The window is already hidden: nothing to hide.
    Hidden,
    /// A closing began: emit the closing event, hide on ack or at `deadline`.
    Closing { nonce: Nonce, deadline: Millis },
    /// A closing of this label is already running; the request joined it.
    AlreadyClosing { nonce: Nonce },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AckStep {
    /// The acknowledgement is for the current closing: hide the window.
    Commit,
    /// Unknown label, wrong or old nonce, cancelled or already committed: ignore.
    Stale,
}

/// A closing that must commit now (its timeout passed, or the exit began).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Expired {
    pub label: &'static str,
    pub nonce: Nonce,
}

#[derive(Clone, Copy, Debug)]
struct Closing {
    label: &'static str,
    nonce: Nonce,
    deadline: Millis,
}

#[derive(Debug)]
pub struct Machine {
    next_nonce: Nonce,
    timeout_ms: u64,
    closings: Vec<Closing>,
    exiting: bool,
}

impl Default for Machine {
    fn default() -> Self {
        Self::new()
    }
}

pub fn participant(label: &str) -> Option<&'static str> {
    PARTICIPANTS.iter().copied().find(|known| *known == label)
}

/// `surface:shown` goes out only when a participant really goes from hidden to shown.
pub fn should_announce_shown(label: &str, was_visible: bool) -> bool {
    !was_visible && participant(label).is_some()
}

impl Machine {
    pub fn new() -> Self {
        Self::with_timeout(ACK_TIMEOUT_MS)
    }

    /// A machine whose timeout differs from the product's (the glue tests shorten it).
    pub fn with_timeout(timeout_ms: u64) -> Self {
        Self {
            next_nonce: 1,
            timeout_ms,
            closings: Vec::new(),
            exiting: false,
        }
    }

    fn position(&self, label: &str) -> Option<usize> {
        self.closings
            .iter()
            .position(|closing| closing.label == label)
    }

    #[allow(dead_code)] // asserted by the policy tests; the glue reads `pending` instead
    pub fn is_closing(&self, label: &str) -> bool {
        self.position(label).is_some()
    }

    pub fn request(&mut self, label: &str, reason: Reason, now: Millis, ctx: Ctx) -> HideStep {
        let Some(label) = participant(label) else {
            return HideStep::HideNow;
        };
        if self.exiting || !reason.is_animated() || !ctx.motion_allowed {
            self.retire(label);
            return HideStep::HideNow;
        }
        if !ctx.visible {
            // A closing for a window nobody can see is moot.
            self.retire(label);
            return HideStep::Hidden;
        }
        if let Some(at) = self.position(label) {
            return HideStep::AlreadyClosing {
                nonce: self.closings[at].nonce,
            };
        }
        let nonce = self.next_nonce;
        self.next_nonce = self.next_nonce.saturating_add(1);
        let deadline = now.saturating_add(self.timeout_ms);
        self.closings.push(Closing {
            label,
            nonce,
            deadline,
        });
        HideStep::Closing { nonce, deadline }
    }

    pub fn ack(&mut self, label: &str, nonce: Nonce) -> AckStep {
        match self.position(label) {
            Some(at) if self.closings[at].nonce == nonce => {
                self.closings.swap_remove(at);
                AckStep::Commit
            }
            _ => AckStep::Stale,
        }
    }

    /// Every closing whose deadline has passed, each exactly once.
    pub fn expire(&mut self, now: Millis) -> Vec<Expired> {
        let mut due = Vec::new();
        self.closings.retain(|closing| {
            let expired = now >= closing.deadline;
            if expired {
                due.push(Expired {
                    label: closing.label,
                    nonce: closing.nonce,
                });
            }
            !expired
        });
        due
    }

    /// A newer show or focus superseded the closing. Returns its nonce.
    pub fn cancel(&mut self, label: &str) -> Option<Nonce> {
        let at = self.position(label)?;
        Some(self.closings.swap_remove(at).nonce)
    }

    /// Retires a closing without a verdict (an immediate hide took over).
    fn retire(&mut self, label: &str) {
        let _ = self.cancel(label);
    }

    /// Graceful exit: every pending closing commits now and nothing animates afterwards.
    pub fn begin_exit(&mut self) -> Vec<Expired> {
        self.exiting = true;
        self.closings
            .drain(..)
            .map(|closing| Expired {
                label: closing.label,
                nonce: closing.nonce,
            })
            .collect()
    }

    pub fn next_deadline(&self) -> Option<Millis> {
        self.closings.iter().map(|closing| closing.deadline).min()
    }
}
