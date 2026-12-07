//! Process-wide icon store and the `icon://` protocol that serves it.
//!
//! Two O(1) structures replace the old per-feature string caches:
//!
//! 1. **Blob map**: content hash (first 128 bits of SHA-256, 32 hex chars) -> PNG bytes
//!    (`Arc<[u8]>`), byte-capped LRU ([`BLOB_BYTE_CAP`]). Identical icons dedupe to one blob.
//! 2. **Source index**: namespaced source key (path, hwnd identity, ...) -> `Option<IconRef>`
//!    per [`IconSource`], count-capped LRU with per-source TTLs. `None` is a cached
//!    negative result. An entry whose blob was evicted counts as a miss.
//!
//! Payloads carry only the icon URL (`http://icon.localhost/<hash>`); the webview fetches the
//! bytes once through the `icon` protocol (immutable cache headers) and decodes them once.
//! No lock is held across extraction, hits clone an `Arc<str>` and never the PNG bytes, and
//! concurrent misses for one key share a single extraction (single flight).

pub(crate) mod lru;
pub(crate) mod preview;
pub(crate) mod protocol;

#[cfg(windows)]
pub(crate) mod hicon;

use self::lru::Lru;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Total PNG bytes retained across every consumer.
pub(crate) const BLOB_BYTE_CAP: usize = 32 * 1024 * 1024;
/// Upper bound for one icon blob (system icons are a few KiB; this only refuses abuse).
pub(crate) const MAX_BLOB_BYTES: usize = 1024 * 1024;
/// Bytes of SHA-256 kept as the identity (128 bits).
const HASH_BYTES: usize = 16;
pub(crate) const HASH_HEX_LEN: usize = HASH_BYTES * 2;
/// How long a concurrent miss waits for the in-flight extraction before extracting itself.
const SINGLE_FLIGHT_WAIT: Duration = Duration::from_secs(3);

/// Origin that serves icons. On Windows WebView2 maps custom schemes to `http://<scheme>.localhost`.
#[cfg(windows)]
pub(crate) const ICON_ORIGIN: &str = "http://icon.localhost";
#[cfg(not(windows))]
pub(crate) const ICON_ORIGIN: &str = "icon://localhost";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct IconHash([u8; HASH_BYTES]);

impl IconHash {
    pub(crate) fn of(bytes: &[u8]) -> Self {
        let digest = Sha256::digest(bytes);
        let mut out = [0u8; HASH_BYTES];
        out.copy_from_slice(&digest[..HASH_BYTES]);
        Self(out)
    }

    pub(crate) fn to_hex(self) -> String {
        let mut text = String::with_capacity(HASH_HEX_LEN);
        for byte in self.0 {
            let _ = write!(text, "{byte:02x}");
        }
        text
    }

    /// Strict parse: exactly 32 lowercase hex characters, nothing else.
    pub(crate) fn parse(text: &str) -> Option<Self> {
        if text.len() != HASH_HEX_LEN {
            return None;
        }
        let mut out = [0u8; HASH_BYTES];
        for (slot, pair) in out.iter_mut().zip(text.as_bytes().chunks_exact(2)) {
            *slot = (hex_value(pair[0])? << 4) | hex_value(pair[1])?;
        }
        Some(Self(out))
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// A stored icon: its identity and the complete URL to send to renderers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IconRef {
    hash: IconHash,
    url: Arc<str>,
}

impl IconRef {
    fn new(hash: IconHash) -> Self {
        Self {
            hash,
            url: Arc::from(format!("{ICON_ORIGIN}/{}", hash.to_hex())),
        }
    }

    #[cfg(test)]
    pub(crate) fn hash(&self) -> IconHash {
        self.hash
    }

    #[cfg(test)]
    pub(crate) fn url(&self) -> &str {
        &self.url
    }

    pub(crate) fn url_string(&self) -> String {
        self.url.to_string()
    }
}

/// Source-key namespaces. Each has its own count cap and the TTLs the old per-feature cache used.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum IconSource {
    /// Taskbar window icons (hwnd + icon identity + process path).
    Window,
    /// Stack browser entries (normalized path).
    Stack,
    /// Process manager rows (executable path).
    Process,
    /// Search result icons (normalized path).
    Search,
    /// Notification center entries (app user model id, or the shell's own marker).
    Notification,
    /// Media session app icons (source app user model id) and album art (track key). Art keys are hashed by the
    /// caller so track text is never stored as a key.
    Media,
}

struct SourcePolicy {
    capacity: usize,
    positive_ttl: Duration,
    negative_ttl: Duration,
}

impl IconSource {
    const ALL: [IconSource; 6] = [
        Self::Window,
        Self::Stack,
        Self::Process,
        Self::Search,
        Self::Notification,
        Self::Media,
    ];

    fn index(self) -> usize {
        match self {
            Self::Window => 0,
            Self::Stack => 1,
            Self::Process => 2,
            Self::Search => 3,
            Self::Notification => 4,
            Self::Media => 5,
        }
    }

    fn policy(self) -> SourcePolicy {
        let half_hour = Duration::from_secs(30 * 60);
        match self {
            Self::Window => SourcePolicy {
                capacity: 512,
                positive_ttl: half_hour,
                negative_ttl: Duration::from_secs(20),
            },
            // Caps are larger than the old 128: entries are a hash, the PNG bytes dedupe in the
            // blob map, and a process list or a long folder otherwise thrashes (RS-29/RS-30).
            Self::Stack => SourcePolicy {
                capacity: 2048,
                positive_ttl: half_hour,
                negative_ttl: Duration::from_secs(30),
            },
            Self::Process => SourcePolicy {
                capacity: 1024,
                positive_ttl: half_hour,
                negative_ttl: Duration::from_secs(30),
            },
            Self::Search => SourcePolicy {
                capacity: 1024,
                positive_ttl: half_hour,
                negative_ttl: Duration::from_secs(30),
            },
            // One entry per toast app; a failed extraction is retried only after a minute.
            Self::Notification => SourcePolicy {
                capacity: 256,
                positive_ttl: half_hour,
                negative_ttl: Duration::from_secs(60),
            },
            // App icons plus a few recent tracks' art; a failed read is retried after a minute.
            Self::Media => SourcePolicy {
                capacity: 128,
                positive_ttl: half_hour,
                negative_ttl: Duration::from_secs(60),
            },
        }
    }
}

struct SourceEntry {
    icon: Option<IconRef>,
    expires_at: Instant,
}

/// Result of a source-index lookup.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Lookup {
    /// A live entry; `None` is a cached "this source has no icon".
    Hit(Option<IconRef>),
    Miss,
}

/// What [`IconStore::resolve`] returns.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Resolved {
    pub(crate) icon: Option<IconRef>,
    pub(crate) cache_hit: bool,
}

struct Flight {
    done: Mutex<Option<Option<IconRef>>>,
    ready: Condvar,
}

#[derive(Default)]
pub(crate) struct IconStoreStats {
    pub(crate) hits: AtomicU64,
    pub(crate) misses: AtomicU64,
    pub(crate) extractions: AtomicU64,
}

pub(crate) struct IconStore {
    blobs: Mutex<Lru<IconHash, Arc<[u8]>>>,
    sources: [Mutex<Lru<String, SourceEntry>>; 6],
    inflight: Mutex<HashMap<(usize, String), Arc<Flight>>>,
    pub(crate) stats: IconStoreStats,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl IconStore {
    pub(crate) fn new(blob_byte_cap: usize) -> Self {
        Self {
            blobs: Mutex::new(Lru::new(usize::MAX, blob_byte_cap)),
            sources: IconSource::ALL
                .map(|source| Mutex::new(Lru::new(source.policy().capacity, usize::MAX))),
            inflight: Mutex::new(HashMap::new()),
            stats: IconStoreStats::default(),
        }
    }

    /// Stores PNG bytes (deduplicated by content) and returns the reference to send to renderers.
    /// Returns `None` for empty or oversized input.
    pub(crate) fn intern_png(&self, png: Vec<u8>) -> Option<IconRef> {
        if png.is_empty() || png.len() > MAX_BLOB_BYTES {
            return None;
        }
        let hash = IconHash::of(&png);
        let mut blobs = lock(&self.blobs);
        if blobs.get(&hash).is_none() {
            let weight = png.len();
            blobs.insert(hash, Arc::from(png), weight);
        }
        drop(blobs);
        Some(IconRef::new(hash))
    }

    /// True while the blob behind `icon` is retained (marks it recently used).
    pub(crate) fn is_retained(&self, icon: &IconRef) -> bool {
        lock(&self.blobs).get(&icon.hash).is_some()
    }

    /// Bytes for `hash`, if still retained. Marks the blob recently used.
    pub(crate) fn blob(&self, hash: &IconHash) -> Option<Arc<[u8]>> {
        lock(&self.blobs).get(hash).cloned()
    }

    pub(crate) fn lookup(&self, source: IconSource, key: &str) -> Lookup {
        self.lookup_at(source, key, Instant::now())
    }

    pub(crate) fn lookup_at(&self, source: IconSource, key: &str, now: Instant) -> Lookup {
        let entry = {
            let mut index = lock(&self.sources[source.index()]);
            let state = index
                .get(key)
                .map(|entry| (entry.expires_at, entry.icon.clone()));
            match state {
                Some((expires_at, icon)) if now < expires_at => Some(icon),
                Some(_) => {
                    index.remove(key);
                    None
                }
                None => None,
            }
        };
        let Some(icon) = entry else {
            return Lookup::Miss;
        };
        if let Some(icon) = &icon {
            // Source entry outlived its blob: a miss, so the caller re-extracts.
            if lock(&self.blobs).get(&icon.hash).is_none() {
                lock(&self.sources[source.index()]).remove(key);
                return Lookup::Miss;
            }
        }
        Lookup::Hit(icon)
    }

    /// Records the extraction result for `key`. `None` records a negative result.
    pub(crate) fn store(
        &self,
        source: IconSource,
        key: String,
        png: Option<Vec<u8>>,
    ) -> Option<IconRef> {
        self.store_at(source, key, png, Instant::now())
    }

    pub(crate) fn store_at(
        &self,
        source: IconSource,
        key: String,
        png: Option<Vec<u8>>,
        now: Instant,
    ) -> Option<IconRef> {
        let icon = png.and_then(|png| self.intern_png(png));
        let policy = source.policy();
        let ttl = if icon.is_some() {
            policy.positive_ttl
        } else {
            policy.negative_ttl
        };
        lock(&self.sources[source.index()]).insert(
            key,
            SourceEntry {
                icon: icon.clone(),
                expires_at: now + ttl,
            },
            1,
        );
        icon
    }

    /// Looks `key` up; on a miss runs `extract` (no lock held) and stores the outcome.
    /// Concurrent misses for the same key wait for the first extraction.
    pub(crate) fn resolve<F>(&self, source: IconSource, key: &str, extract: F) -> Resolved
    where
        F: FnOnce() -> Option<Vec<u8>>,
    {
        if let Lookup::Hit(icon) = self.lookup(source, key) {
            self.stats.hits.fetch_add(1, Ordering::Relaxed);
            return Resolved {
                icon,
                cache_hit: true,
            };
        }
        self.stats.misses.fetch_add(1, Ordering::Relaxed);

        let flight_key = (source.index(), key.to_string());
        let existing = {
            let mut inflight = lock(&self.inflight);
            match inflight.get(&flight_key) {
                Some(flight) => Some(Arc::clone(flight)),
                None => {
                    inflight.insert(
                        flight_key.clone(),
                        Arc::new(Flight {
                            done: Mutex::new(None),
                            ready: Condvar::new(),
                        }),
                    );
                    None
                }
            }
        };
        if let Some(flight) = existing {
            let guard = lock(&flight.done);
            let (guard, _) = flight
                .ready
                .wait_timeout_while(guard, SINGLE_FLIGHT_WAIT, |done| done.is_none())
                .unwrap_or_else(|poison| poison.into_inner());
            if let Some(result) = guard.clone() {
                return Resolved {
                    icon: result,
                    cache_hit: true,
                };
            }
            drop(guard);
            // The leader is slow or died: fall through and extract without single flight.
            self.stats.extractions.fetch_add(1, Ordering::Relaxed);
            let icon = self.store(source, key.to_string(), extract());
            return Resolved {
                icon,
                cache_hit: false,
            };
        }

        let leader = FlightLeader {
            store: self,
            key: flight_key,
            result: None,
        };
        self.stats.extractions.fetch_add(1, Ordering::Relaxed);
        let icon = self.store(source, key.to_string(), extract());
        leader.finish(icon.clone());
        Resolved {
            icon,
            cache_hit: false,
        }
    }

    #[cfg(test)]
    pub(crate) fn blob_bytes(&self) -> usize {
        lock(&self.blobs).weight()
    }

    #[cfg(test)]
    pub(crate) fn blob_count(&self) -> usize {
        lock(&self.blobs).len()
    }

    #[cfg(test)]
    pub(crate) fn inflight_len(&self) -> usize {
        lock(&self.inflight).len()
    }
}

/// Publishes the leader's result to waiters and unregisters the flight, even if the extractor panics.
struct FlightLeader<'a> {
    store: &'a IconStore,
    key: (usize, String),
    result: Option<Option<IconRef>>,
}

impl FlightLeader<'_> {
    fn finish(mut self, icon: Option<IconRef>) {
        self.result = Some(icon);
    }
}

impl Drop for FlightLeader<'_> {
    fn drop(&mut self) {
        let flight = lock(&self.store.inflight).remove(&self.key);
        if let Some(flight) = flight {
            // A panicking extractor publishes "no icon" so waiters stop waiting.
            *lock(&flight.done) = Some(self.result.take().unwrap_or(None));
            flight.ready.notify_all();
        }
    }
}

static GLOBAL: LazyLock<IconStore> = LazyLock::new(|| IconStore::new(BLOB_BYTE_CAP));

/// The one process-wide icon store.
pub(crate) fn global() -> &'static IconStore {
    &GLOBAL
}

/// 1x1 transparent PNG (placeholder for tray items whose native icon cannot be copied).
pub(crate) const TRANSPARENT_PIXEL_PNG: [u8; 68] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5, 0x1c, 0x0c,
    0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x60, 0x60, 0x00, 0x00,
    0x00, 0x03, 0x00, 0x01, 0x2b, 0x09, 0x4d, 0x84, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
    0xae, 0x42, 0x60, 0x82,
];

/// URL of the stored transparent pixel; empty only if the store refuses the (tiny) blob.
pub(crate) fn transparent_pixel_url() -> String {
    url_or_empty(global().intern_png(TRANSPARENT_PIXEL_PNG.to_vec()).as_ref())
}

/// Renderer-facing URL string for an optional icon (`""` means "no icon", the renderer shows its glyph).
pub(crate) fn url_or_empty(icon: Option<&IconRef>) -> String {
    icon.map(IconRef::url_string).unwrap_or_default()
}

/// Test-only: real shell icon extraction (`SHGetFileInfoW` / `IShellItemImageFactory`) flakes when many fresh test
/// threads run it at once, so every test that does a real extraction holds this guard (poison-tolerant).
#[cfg(all(test, windows))]
pub(crate) fn real_shell_icon_test_guard() -> std::sync::MutexGuard<'static, ()> {
    static REAL_SHELL_ICON_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    REAL_SHELL_ICON_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::mpsc;
    use std::thread;

    fn png(seed: u8, len: usize) -> Vec<u8> {
        let mut bytes = vec![seed; len.max(1)];
        bytes[0] = 0x89;
        bytes
    }

    #[test]
    fn legacy_persisted_records_with_data_urls_load_without_an_icon() {
        // Older builds could carry `iconDataUrl` on stack items and pinned folders. The field
        // no longer exists: it is ignored on read, never mapped onto `iconUrl`, never re-saved.
        let legacy = r#"{"path":"C:\\a.txt","name":"a.txt","kind":"file","typeLabel":"TXT",
            "iconDataUrl":"data:image/png;base64,AAAA","sizeBytes":1,"modifiedAt":null,
            "isHidden":false,"isReadonly":false,"isSystem":false,"isSymlink":false,
            "isReparsePoint":false}"#;
        let item: crate::stack_popup::StackItem =
            serde_json::from_str(legacy).expect("legacy stack item still parses");
        assert_eq!(item.icon_url, None);
        let resaved = serde_json::to_string(&item).expect("serialize");
        assert!(!resaved.contains("iconDataUrl") && !resaved.contains("base64"));

        let pin: crate::stack_popup::PinnedStackFolder = serde_json::from_str(
            r#"{"id":"1","name":"n","path":"C:\\p","iconDataUrl":"data:image/png;base64,AAAA"}"#,
        )
        .expect("legacy pin parses");
        let resaved = serde_json::to_string(&pin).expect("serialize");
        assert!(!resaved.contains("icon"));
    }

    #[test]
    fn hash_is_128_bit_lowercase_hex_and_parse_is_strict() {
        let hash = IconHash::of(b"png");
        let hex = hash.to_hex();
        assert_eq!(hex.len(), 32);
        assert!(hex
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)));
        assert_eq!(IconHash::parse(&hex), Some(hash));
        assert_eq!(IconHash::parse(&hex.to_uppercase()), None);
        assert_eq!(IconHash::parse(&hex[..31]), None);
        assert_eq!(IconHash::parse(&format!("{hex}0")), None);
        assert_eq!(IconHash::parse("../../etc/passwd/0123456789abcd"), None);
        assert_eq!(IconHash::parse(&"g".repeat(32)), None);
        assert_eq!(IconHash::parse(""), None);
    }

    #[test]
    fn identical_pngs_dedupe_to_one_blob_and_one_url() {
        let store = IconStore::new(1024 * 1024);
        let a = store.intern_png(png(1, 100)).expect("stored");
        let b = store.intern_png(png(1, 100)).expect("stored");
        let c = store.intern_png(png(2, 100)).expect("stored");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_eq!(store.blob_count(), 2);
        assert!(a.url().starts_with(ICON_ORIGIN));
        assert!(a.url().ends_with(&a.hash().to_hex()));
    }

    #[test]
    fn hit_returns_the_same_shared_url_without_cloning_bytes() {
        let store = IconStore::new(1024 * 1024);
        let stored = store
            .store(IconSource::Process, "c:\\a.exe".into(), Some(png(3, 4096)))
            .expect("icon");
        let Lookup::Hit(Some(hit)) = store.lookup(IconSource::Process, "c:\\a.exe") else {
            panic!("expected a hit");
        };
        assert!(
            Arc::ptr_eq(&stored.url, &hit.url),
            "hit shares the URL allocation"
        );
        let first = store.blob(&hit.hash()).expect("blob");
        let second = store.blob(&hit.hash()).expect("blob");
        assert!(Arc::ptr_eq(&first, &second), "blob reads share the bytes");
    }

    #[test]
    fn negative_results_are_cached_with_their_own_ttl() {
        let store = IconStore::new(1024 * 1024);
        let now = Instant::now();
        assert!(store
            .store_at(IconSource::Search, "k".into(), None, now)
            .is_none());
        assert_eq!(
            store.lookup_at(IconSource::Search, "k", now + Duration::from_secs(29)),
            Lookup::Hit(None)
        );
        assert_eq!(
            store.lookup_at(IconSource::Search, "k", now + Duration::from_secs(31)),
            Lookup::Miss,
            "negative TTL for search is 30 s"
        );
    }

    #[test]
    fn positive_ttl_matches_the_old_cache_and_expired_entries_are_dropped_lazily() {
        let store = IconStore::new(1024 * 1024);
        let now = Instant::now();
        store.store_at(IconSource::Window, "w".into(), Some(png(4, 64)), now);
        assert!(matches!(
            store.lookup_at(IconSource::Window, "w", now + Duration::from_secs(29 * 60)),
            Lookup::Hit(Some(_))
        ));
        assert_eq!(
            store.lookup_at(IconSource::Window, "w", now + Duration::from_secs(31 * 60)),
            Lookup::Miss
        );
        // Window negatives live 20 s, not 30.
        store.store_at(IconSource::Window, "n".into(), None, now);
        assert_eq!(
            store.lookup_at(IconSource::Window, "n", now + Duration::from_secs(21)),
            Lookup::Miss
        );
    }

    #[test]
    fn evicted_blob_turns_a_source_hit_into_a_miss() {
        // Cap fits exactly two 100-byte blobs.
        let store = IconStore::new(200);
        store.store(IconSource::Stack, "a".into(), Some(png(1, 100)));
        store.store(IconSource::Stack, "b".into(), Some(png(2, 100)));
        store.store(IconSource::Stack, "c".into(), Some(png(3, 100)));
        assert_eq!(store.blob_count(), 2);
        assert_eq!(store.lookup(IconSource::Stack, "a"), Lookup::Miss);
        assert!(matches!(
            store.lookup(IconSource::Stack, "c"),
            Lookup::Hit(Some(_))
        ));
        assert!(store.blob_bytes() <= 200);
    }

    #[test]
    fn source_index_is_count_capped_per_namespace() {
        let store = IconStore::new(8 * 1024 * 1024);
        let cap = IconSource::Window.policy().capacity;
        for index in 0..cap + 10 {
            store.store(IconSource::Window, format!("k{index}"), None);
        }
        assert_eq!(store.lookup(IconSource::Window, "k0"), Lookup::Miss);
        assert_eq!(
            store.lookup(IconSource::Window, &format!("k{}", cap + 9)),
            Lookup::Hit(None)
        );
        // A different namespace is unaffected.
        assert_eq!(store.lookup(IconSource::Search, "k0"), Lookup::Miss);
    }

    #[test]
    fn rejects_empty_and_oversized_blobs() {
        let store = IconStore::new(8 * 1024 * 1024);
        assert!(store.intern_png(Vec::new()).is_none());
        assert!(store.intern_png(png(1, MAX_BLOB_BYTES + 1)).is_none());
        assert!(store
            .store(IconSource::Process, "x".into(), Some(Vec::new()))
            .is_none());
        assert_eq!(
            store.lookup(IconSource::Process, "x"),
            Lookup::Hit(None),
            "failed extraction is cached negatively"
        );
    }

    #[test]
    fn resolve_extracts_once_and_reuses_the_hit() {
        let store = IconStore::new(1024 * 1024);
        let calls = AtomicUsize::new(0);
        let first = store.resolve(IconSource::Process, "p", || {
            calls.fetch_add(1, Ordering::SeqCst);
            Some(png(9, 50))
        });
        let second = store.resolve(IconSource::Process, "p", || {
            calls.fetch_add(1, Ordering::SeqCst);
            Some(png(8, 50))
        });
        assert!(!first.cache_hit);
        assert!(second.cache_hit);
        assert_eq!(first.icon, second.icon);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(store.inflight_len(), 0);
    }

    #[test]
    fn cache_hit_is_available_while_a_miss_extracts() {
        let store = Arc::new(IconStore::new(1024 * 1024));
        store.store(IconSource::Process, "cached".into(), Some(png(5, 64)));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let slow_store = Arc::clone(&store);
        let slow = thread::spawn(move || {
            slow_store.resolve(IconSource::Process, "slow", || {
                started_tx.send(()).expect("signal");
                release_rx
                    .recv_timeout(Duration::from_secs(2))
                    .expect("released");
                Some(png(6, 64))
            })
        });
        started_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("extraction started");
        let started = Instant::now();
        let hit = store.resolve(IconSource::Process, "cached", || {
            panic!("cache hit must not extract")
        });
        assert!(hit.cache_hit && hit.icon.is_some());
        assert!(
            started.elapsed() < Duration::from_millis(200),
            "hit waited behind a slow miss"
        );
        release_tx.send(()).expect("release");
        assert!(slow.join().expect("join").icon.is_some());
    }

    #[test]
    fn concurrent_misses_for_one_key_share_one_extraction() {
        let store = Arc::new(IconStore::new(1024 * 1024));
        let calls = Arc::new(AtomicUsize::new(0));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let leader = {
            let store = Arc::clone(&store);
            let calls = Arc::clone(&calls);
            thread::spawn(move || {
                store.resolve(IconSource::Stack, "same", move || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    started_tx.send(()).expect("signal");
                    release_rx
                        .recv_timeout(Duration::from_secs(2))
                        .expect("released");
                    Some(png(7, 64))
                })
            })
        };
        started_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("leader extracting");
        let followers: Vec<_> = (0..4)
            .map(|_| {
                let store = Arc::clone(&store);
                let calls = Arc::clone(&calls);
                thread::spawn(move || {
                    store.resolve(IconSource::Stack, "same", move || {
                        calls.fetch_add(1, Ordering::SeqCst);
                        Some(png(7, 64))
                    })
                })
            })
            .collect();
        thread::sleep(Duration::from_millis(50));
        release_tx.send(()).expect("release");
        let leader_icon = leader.join().expect("join").icon;
        for follower in followers {
            assert_eq!(follower.join().expect("join").icon, leader_icon);
        }
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "one extraction for 5 callers"
        );
        assert_eq!(store.inflight_len(), 0);
    }

    #[test]
    fn a_panicking_extractor_releases_waiters_and_the_flight() {
        let store = Arc::new(IconStore::new(1024 * 1024));
        let panicking = {
            let store = Arc::clone(&store);
            thread::spawn(move || {
                store.resolve(IconSource::Search, "boom", || panic!("extractor failed"))
            })
        };
        assert!(panicking.join().is_err());
        assert_eq!(store.inflight_len(), 0, "flight unregistered after panic");
        let again = store.resolve(IconSource::Search, "boom", || Some(png(1, 10)));
        assert!(again.icon.is_some());
    }
}
