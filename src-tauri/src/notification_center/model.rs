//! The pure notification-center model: a bounded, newest-first list of notifications plus the Focus Assist and
//! banner-suppression decisions. `std` + `serde` (+ the `specta` derive for the generated bindings) only, so it is
//! testable without Win32 (`tests/notification_center_model.rs` includes this file by path).
//!
//! Notification text is untrusted app content: it is stripped of control characters and capped here, held in memory
//! only, and never persisted or logged.

use serde::Serialize;
use std::collections::{HashMap, HashSet, VecDeque};

/// Most notifications kept; the oldest is evicted first.
pub const MAX_ENTRIES: usize = 100;
pub const MAX_TITLE_CHARS: usize = 200;
pub const MAX_BODY_CHARS: usize = 500;
pub const MAX_APP_NAME_CHARS: usize = 100;
/// Icon store URLs are 54 chars; anything longer than this is not one and is dropped.
pub const MAX_ICON_URL_CHARS: usize = 128;
/// App ids longer than this are shortened (with a hash of the whole id) inside entry ids, so every entry id has a
/// bounded size and the feed frame stays under its cap.
pub const MAX_APP_ID_CHARS: usize = 128;
/// Evicted, dismissed or cleared Windows ids remembered so the poller does not list a toast Windows still holds.
const MAX_SKIPPED_IDS: usize = 1024;

/// `QUERY_USER_NOTIFICATION_STATE` values the model understands.
const QUNS_BUSY: i32 = 2;
const QUNS_RUNNING_D3D_FULL_SCREEN: i32 = 3;
const QUNS_PRESENTATION_MODE: i32 = 4;
const QUNS_ACCEPTS_NOTIFICATIONS: i32 = 5;
const QUNS_QUIET_TIME: i32 = 6;

/// Removes control characters, trims, keeps at most `max_chars` Unicode scalar values, then trims again.
pub fn sanitize_text(text: &str, max_chars: usize) -> String {
    let cleaned: String = text.chars().filter(|c| !c.is_control()).collect();
    let capped: String = cleaned.trim().chars().take(max_chars).collect();
    capped.trim().to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum NotificationSource {
    Windows,
    Jasonshell,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NotificationEntry {
    pub id: String,
    pub source: NotificationSource,
    pub app_name: String,
    pub title: String,
    pub body: String,
    #[specta(type = specta_typescript::Number)]
    pub arrived_at_ms: u64,
    /// Icon store URL of the app's icon; `""` means none (the renderer shows an initial-letter fallback).
    pub icon_url: String,
}

impl NotificationEntry {
    /// Builds an entry with every text field cleaned and capped. The id is kept verbatim.
    pub fn sanitized(
        id: &str,
        source: NotificationSource,
        app_name: &str,
        title: &str,
        body: &str,
        arrived_at_ms: u64,
    ) -> Self {
        Self {
            id: id.to_string(),
            source,
            app_name: sanitize_text(app_name, MAX_APP_NAME_CHARS),
            title: sanitize_text(title, MAX_TITLE_CHARS),
            body: sanitize_text(body, MAX_BODY_CHARS),
            arrived_at_ms,
            icon_url: String::new(),
        }
    }

    /// Sets the icon URL: control characters stripped, trimmed; a value over `MAX_ICON_URL_CHARS` is dropped.
    #[must_use]
    pub fn with_icon_url(mut self, url: &str) -> Self {
        let cleaned: String = url.chars().filter(|c| !c.is_control()).collect();
        let cleaned = cleaned.trim();
        self.icon_url = if cleaned.chars().count() <= MAX_ICON_URL_CHARS {
            cleaned.to_string()
        } else {
            String::new()
        };
        self
    }
}

/// `win:<appId>:<toastId>`: the toast id is only unique per app.
pub fn windows_entry_id(app_id: &str, toast_id: u32) -> String {
    if app_id.chars().count() <= MAX_APP_ID_CHARS {
        return format!("win:{app_id}:{toast_id}");
    }
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    app_id.hash(&mut hasher);
    let head: String = app_id.chars().take(MAX_APP_ID_CHARS - 20).collect();
    format!("win:{head}~{:016x}:{toast_id}", hasher.finish())
}

/// `js:<seq>`
pub fn jasonshell_entry_id(seq: u64) -> String {
    format!("js:{seq}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "lowercase")]
pub enum AccessState {
    Granted,
    Denied,
    Unavailable,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum FocusAssist {
    Off,
    QuietHours,
    Busy,
    Presentation,
    Fullscreen,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct NotificationCenterSnapshot {
    pub access: AccessState,
    pub entries: Vec<NotificationEntry>,
    pub unread_count: u32,
    pub do_not_disturb: bool,
    pub focus_assist: FocusAssist,
}

/// Maps a `QUERY_USER_NOTIFICATION_STATE` value to the Focus Assist label.
pub fn focus_assist_from_quns(quns: i32) -> FocusAssist {
    match quns {
        QUNS_ACCEPTS_NOTIFICATIONS => FocusAssist::Off,
        QUNS_QUIET_TIME => FocusAssist::QuietHours,
        QUNS_BUSY => FocusAssist::Busy,
        QUNS_PRESENTATION_MODE => FocusAssist::Presentation,
        QUNS_RUNNING_D3D_FULL_SCREEN => FocusAssist::Fullscreen,
        _ => FocusAssist::Unknown,
    }
}

/// Whether a JasonShell banner (and its chime) must be dropped: Do Not Disturb always, Windows quiet states only
/// when following Focus Assist.
pub fn should_suppress_banner(do_not_disturb: bool, follow_focus_assist: bool, quns: i32) -> bool {
    do_not_disturb
        || (follow_focus_assist
            && matches!(
                quns,
                QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE | QUNS_QUIET_TIME
            ))
}

/// What clicking an entry opens. Rust-only: it lives beside the entry in the store and never reaches the feed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivationTarget {
    /// A Windows toast: the full (unhashed) AppUserModelID of the app that raised it.
    WindowsApp { app_id: String },
    /// A JasonShell Quick Command completion: the key of the stored run target.
    QuickCommandRun { key: String },
}

/// How the glue should activate an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActivationPlan {
    /// Not listed (never seen, dismissed, cleared, reconciled away or evicted).
    NotFound,
    /// Listed without a target: the glue only removes it.
    NoTarget,
    WindowsApp {
        app_id: String,
    },
    QuickCommandRun {
        key: String,
    },
}

/// Ids whose activation is running: a second click on the same row while the first is in flight is a no-op.
#[derive(Debug, Default)]
pub struct InFlightIds {
    ids: HashSet<String>,
}

impl InFlightIds {
    /// `false` when `id` is already in flight.
    pub fn try_begin(&mut self, id: &str) -> bool {
        self.ids.insert(id.to_string())
    }

    pub fn finish(&mut self, id: &str) {
        self.ids.remove(id);
    }
}

/// Values parked for a single later claim, oldest first and bounded: the same key replaces its value and becomes the
/// newest, and parking past the cap evicts the oldest.
#[derive(Debug)]
pub struct PendingOpens<T> {
    cap: usize,
    items: VecDeque<(String, T)>,
}

#[allow(dead_code)]
impl<T> PendingOpens<T> {
    pub fn new(cap: usize) -> Self {
        Self {
            cap,
            items: VecDeque::new(),
        }
    }

    pub fn park(&mut self, key: &str, value: T) {
        self.items.retain(|(existing, _)| existing != key);
        self.items.push_back((key.to_string(), value));
        while self.items.len() > self.cap {
            self.items.pop_front();
        }
    }

    /// One-shot: the value leaves with the claim.
    pub fn claim(&mut self, key: &str) -> Option<T> {
        let at = self
            .items
            .iter()
            .position(|(existing, _)| existing == key)?;
        self.items.remove(at).map(|(_, value)| value)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Bounded newest-first notification list with a read marker.
#[derive(Debug, Default)]
pub struct NotificationStore {
    entries: Vec<NotificationEntry>,
    targets: HashMap<String, ActivationTarget>,
    last_read_ms: Option<u64>,
    skipped: HashSet<String>,
    skipped_order: VecDeque<String>,
}

// The read accessors (`entries`, `len`, `is_empty`) are the model's tested API; the glue reads through `snapshot`.
#[allow(dead_code)]
impl NotificationStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts by arrival time (newest first; a tie goes ahead of the older push). An id already listed, or one
    /// remembered as evicted, dismissed or cleared, is left alone and reports `false`; so does an entry that is
    /// older than everything in a full list and is evicted at once. When the list overflows, the oldest JasonShell
    /// entry other than the one just inserted goes first; with none, the oldest entry overall goes (the new one only
    /// when it is genuinely the oldest). An evicted Windows id is remembered until Windows drops the toast.
    pub fn push(&mut self, entry: NotificationEntry) -> bool {
        self.insert(entry, None)
    }

    /// `push` that also remembers what clicking the entry opens. The target is kept only when the entry is inserted
    /// and survives; it is dropped with the entry by every removal path.
    pub fn push_with_target(&mut self, entry: NotificationEntry, target: ActivationTarget) -> bool {
        self.insert(entry, Some(target))
    }

    pub fn activation_target(&self, id: &str) -> Option<&ActivationTarget> {
        self.targets.get(id)
    }

    pub fn activation_plan(&self, id: &str) -> ActivationPlan {
        if self.get(id).is_none() {
            return ActivationPlan::NotFound;
        }
        match self.targets.get(id) {
            None => ActivationPlan::NoTarget,
            Some(ActivationTarget::WindowsApp { app_id }) => ActivationPlan::WindowsApp {
                app_id: app_id.clone(),
            },
            Some(ActivationTarget::QuickCommandRun { key }) => {
                ActivationPlan::QuickCommandRun { key: key.clone() }
            }
        }
    }

    fn insert(&mut self, entry: NotificationEntry, target: Option<ActivationTarget>) -> bool {
        if self.knows(&entry.id) {
            return false;
        }
        let at = self
            .entries
            .iter()
            .position(|existing| existing.arrived_at_ms <= entry.arrived_at_ms)
            .unwrap_or(self.entries.len());
        let id = entry.id.clone();
        self.entries.insert(at, entry);
        if self.entries.len() > MAX_ENTRIES {
            let evict = self
                .entries
                .iter()
                .rposition(|existing| {
                    existing.source == NotificationSource::Jasonshell && existing.id != id
                })
                .unwrap_or(self.entries.len() - 1);
            let gone = self.entries.remove(evict);
            self.targets.remove(&gone.id);
            self.skip_windows(&gone);
        }
        let kept = self.get(&id).is_some();
        if let (true, Some(target)) = (kept, target) {
            self.targets.insert(id, target);
        }
        kept
    }

    /// Listed, or remembered as evicted, dismissed or cleared (the poller must not read or re-list it).
    pub fn knows(&self, id: &str) -> bool {
        self.skipped.contains(id) || self.get(id).is_some()
    }

    fn skip_windows(&mut self, entry: &NotificationEntry) {
        if entry.source != NotificationSource::Windows || !self.skipped.insert(entry.id.clone()) {
            return;
        }
        self.skipped_order.push_back(entry.id.clone());
        while self.skipped_order.len() > MAX_SKIPPED_IDS {
            if let Some(old) = self.skipped_order.pop_front() {
                self.skipped.remove(&old);
            }
        }
    }

    pub fn entries(&self) -> &[NotificationEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&NotificationEntry> {
        self.entries.iter().find(|entry| entry.id == id)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let Some(at) = self.entries.iter().position(|entry| entry.id == id) else {
            return false;
        };
        let gone = self.entries.remove(at);
        self.targets.remove(&gone.id);
        self.skip_windows(&gone);
        true
    }

    /// Removes exactly the listed ids (unknown ids are ignored); the Windows ones are remembered like `remove`.
    /// Entries that are not named, such as ones that arrived meanwhile, stay.
    pub fn remove_many(&mut self, ids: &HashSet<String>) {
        let mut kept = Vec::with_capacity(self.entries.len());
        for entry in std::mem::take(&mut self.entries) {
            if ids.contains(&entry.id) {
                self.targets.remove(&entry.id);
                self.skip_windows(&entry);
            } else {
                kept.push(entry);
            }
        }
        self.entries = kept;
    }

    /// Empties the list; the Windows ids are remembered so a toast still in the Action Center is not listed again.
    pub fn clear(&mut self) {
        self.targets.clear();
        for entry in std::mem::take(&mut self.entries) {
            self.skip_windows(&entry);
        }
    }

    /// Drops the Windows entries whose id is not in `present` and returns their ids. JasonShell entries stay.
    pub fn reconcile(&mut self, present: &HashSet<String>) -> Vec<String> {
        // A remembered id Windows no longer lists can be forgotten.
        self.skipped.retain(|id| present.contains(id));
        self.skipped_order.retain(|id| present.contains(id));
        let mut removed = Vec::new();
        self.entries.retain(|entry| {
            let gone = entry.source == NotificationSource::Windows && !present.contains(&entry.id);
            if gone {
                removed.push(entry.id.clone());
            }
            !gone
        });
        for id in &removed {
            self.targets.remove(id);
        }
        removed
    }

    pub fn mark_read(&mut self, now_ms: u64) {
        self.last_read_ms = Some(now_ms);
    }

    /// Entries that arrived strictly after the last `mark_read` (all of them before the first mark).
    pub fn unread_count(&self) -> u32 {
        let unread = self
            .entries
            .iter()
            .filter(|entry| {
                self.last_read_ms
                    .is_none_or(|read| entry.arrived_at_ms > read)
            })
            .count();
        u32::try_from(unread).unwrap_or(u32::MAX)
    }

    pub fn snapshot(
        &self,
        access: AccessState,
        do_not_disturb: bool,
        focus_assist: FocusAssist,
    ) -> NotificationCenterSnapshot {
        NotificationCenterSnapshot {
            access,
            entries: self.entries.clone(),
            unread_count: self.unread_count(),
            do_not_disturb,
            focus_assist,
        }
    }
}
