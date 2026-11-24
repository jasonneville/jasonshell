//! Window preview PNGs, served by the same `icon` protocol under `/preview/<hash>`.
//!
//! Previews show the contents of other applications' windows, so they live in their own
//! small, short-lived namespace: byte- and count-capped, released when the preview or the
//! gallery hides, served with `Cache-Control: no-store`, and only to the task-preview and
//! task-gallery webviews.

use super::lru::Lru;
use super::{IconHash, ICON_ORIGIN};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

/// Latest-N retention: the gallery shows one thumbnail per window.
pub(crate) const PREVIEW_MAX_ENTRIES: usize = 32;
pub(crate) const PREVIEW_BYTE_CAP: usize = 8 * 1024 * 1024;
/// URL path segment that selects the preview namespace.
pub(crate) const PREVIEW_PATH_PREFIX: &str = "preview";

pub(crate) struct PreviewStore {
    entries: Mutex<Lru<IconHash, Arc<[u8]>>>,
    /// Bumped by every `clear()`. A capture that started before a clear must not publish into the
    /// store afterwards (the preview or gallery it was for is gone).
    epoch: AtomicU64,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

impl PreviewStore {
    pub(crate) fn new(max_entries: usize, byte_cap: usize) -> Self {
        Self {
            entries: Mutex::new(Lru::new(max_entries, byte_cap)),
            epoch: AtomicU64::new(0),
        }
    }

    /// Stores a PNG and returns its complete protocol URL, or `None` for empty or oversized input.
    pub(crate) fn insert(&self, png: Vec<u8>) -> Option<String> {
        if png.is_empty() {
            return None;
        }
        let hash = IconHash::of(&png);
        let weight = png.len();
        if !lock(&self.entries).insert(hash, Arc::from(png), weight) {
            return None;
        }
        Some(url_for(hash))
    }

    pub(crate) fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    /// Like [`insert`](Self::insert), but refuses (returns `None`) when the store was cleared since
    /// `epoch` was read, so an in-flight capture cannot outlive the hide that cleared the store.
    pub(crate) fn insert_if_epoch(&self, png: Vec<u8>, epoch: u64) -> Option<String> {
        if png.is_empty() {
            return None;
        }
        let hash = IconHash::of(&png);
        let weight = png.len();
        let mut entries = lock(&self.entries);
        if self.epoch.load(Ordering::Acquire) != epoch {
            return None;
        }
        if !entries.insert(hash, Arc::from(png), weight) {
            return None;
        }
        Some(url_for(hash))
    }

    pub(crate) fn get(&self, hash: &IconHash) -> Option<Arc<[u8]>> {
        lock(&self.entries).get(hash).cloned()
    }

    /// Drops every retained preview (called when the preview or gallery hides).
    pub(crate) fn clear(&self) {
        let mut entries = lock(&self.entries);
        self.epoch.fetch_add(1, Ordering::AcqRel);
        entries.clear();
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        lock(&self.entries).len()
    }
}

pub(crate) fn url_for(hash: IconHash) -> String {
    format!("{ICON_ORIGIN}/{PREVIEW_PATH_PREFIX}/{}", hash.to_hex())
}

static GLOBAL: LazyLock<PreviewStore> =
    LazyLock::new(|| PreviewStore::new(PREVIEW_MAX_ENTRIES, PREVIEW_BYTE_CAP));

pub(crate) fn global() -> &'static PreviewStore {
    &GLOBAL
}

/// 1x1 transparent PNG used while a native DWM thumbnail is drawn over the webview.
const PLACEHOLDER_PNG: [u8; 68] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x04, 0x00, 0x00, 0x00, 0xb5, 0x1c, 0x0c,
    0x02, 0x00, 0x00, 0x00, 0x0b, 0x49, 0x44, 0x41, 0x54, 0x78, 0xda, 0x63, 0x60, 0x60, 0x00, 0x00,
    0x00, 0x03, 0x00, 0x01, 0x2b, 0x09, 0x4d, 0x84, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44,
    0xae, 0x42, 0x60, 0x82,
];

/// Registers the placeholder in the preview store and returns its URL.
pub(crate) fn placeholder_url() -> Option<String> {
    global().insert(PLACEHOLDER_PNG.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_are_count_and_byte_capped_and_clear_releases_everything() {
        let store = PreviewStore::new(3, 1000);
        let mut urls = Vec::new();
        for seed in 0..5u8 {
            urls.push(store.insert(vec![seed + 1; 100]).expect("stored"));
        }
        assert_eq!(store.len(), 3, "only the latest 3 are retained");
        let oldest = IconHash::of(&[1u8; 100]);
        assert!(store.get(&oldest).is_none());
        assert!(urls[4].starts_with(&format!("{ICON_ORIGIN}/preview/")));
        store.clear();
        assert_eq!(store.len(), 0);
        assert!(store.get(&IconHash::of(&[5u8; 100])).is_none());
    }

    #[test]
    fn a_capture_in_flight_during_a_clear_is_not_published_afterwards() {
        let store = PreviewStore::new(4, 1000);
        let epoch = store.epoch();
        assert!(
            store.insert_if_epoch(vec![1; 10], epoch).is_some(),
            "same epoch publishes"
        );
        store.clear();
        assert!(
            store.insert_if_epoch(vec![2; 10], epoch).is_none(),
            "a capture that started before the hide must not repopulate the store"
        );
        assert_eq!(store.len(), 0);
        assert!(store.insert_if_epoch(vec![3; 10], store.epoch()).is_some());
    }

    #[test]
    fn oversized_and_empty_previews_are_refused() {
        let store = PreviewStore::new(4, 50);
        assert!(store.insert(Vec::new()).is_none());
        assert!(store.insert(vec![1; 51]).is_none());
    }

    #[test]
    fn placeholder_is_a_real_png() {
        let decoder = png::Decoder::new(std::io::Cursor::new(PLACEHOLDER_PNG.to_vec()));
        let mut reader = decoder.read_info().expect("valid placeholder png");
        let mut out = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut out).expect("frame");
        assert_eq!((info.width, info.height), (1, 1));
    }
}
