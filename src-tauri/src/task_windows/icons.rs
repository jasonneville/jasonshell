use super::scan_policy::WmGetIconCache;
use crate::icon_store::{self, hicon, IconSource, IconStore};
use crate::sync_ext::LockExt;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassLongPtrW, SendMessageTimeoutW, GCLP_HICON, GCLP_HICONSM, HICON, ICON_BIG, ICON_SMALL,
    ICON_SMALL2, SMTO_ABORTIFHUNG, SMTO_ERRORONEXIT, WM_GETICON,
};

/// Wire value for "this window has no icon": the renderer shows its fallback glyph.
pub(super) const NO_ICON_URL: &str = "";

const WM_GETICON_TIMEOUT_MS: u32 = 25;
const LAST_WINDOW_ICON_CAPACITY: usize = 256;

const HUNG_ICON_BACKOFF_TTL: Duration = Duration::from_secs(5);
const HUNG_ICON_BACKOFF_CAPACITY: usize = 256;

/// Short backoff for windows whose message loop did not answer `WM_GETICON`, keyed by
/// (hwnd, pid) so a reused HWND is never penalised. Entries expire (never permanent).
pub(super) struct HungIconBackoff {
    ttl: Duration,
    entries: HashMap<(isize, u32), Instant>,
}

impl HungIconBackoff {
    pub(super) fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: HashMap::new(),
        }
    }

    pub(super) fn should_skip(&self, hwnd: isize, pid: u32, now: Instant) -> bool {
        self.entries
            .get(&(hwnd, pid))
            .is_some_and(|recorded_at| now < *recorded_at + self.ttl)
    }

    pub(super) fn record_unresponsive(&mut self, hwnd: isize, pid: u32, now: Instant) {
        let ttl = self.ttl;
        self.entries
            .retain(|_, recorded_at| now < *recorded_at + ttl);
        if self.entries.len() >= HUNG_ICON_BACKOFF_CAPACITY {
            self.entries.clear();
        }
        self.entries.insert((hwnd, pid), now);
    }

    pub(super) fn record_responsive(&mut self, hwnd: isize, pid: u32) {
        self.entries.remove(&(hwnd, pid));
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }
}

static HUNG_ICON_BACKOFF: OnceLock<Mutex<HungIconBackoff>> = OnceLock::new();
/// Last icon returned per (hwnd, pid); served while a hung window is in backoff.
static LAST_WINDOW_ICON: OnceLock<Mutex<HashMap<(isize, u32), String>>> = OnceLock::new();

fn hung_icon_backoff() -> &'static Mutex<HungIconBackoff> {
    HUNG_ICON_BACKOFF.get_or_init(|| Mutex::new(HungIconBackoff::new(HUNG_ICON_BACKOFF_TTL)))
}

fn last_window_icons() -> &'static Mutex<HashMap<(isize, u32), String>> {
    LAST_WINDOW_ICON.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remember_window_icon(key: (isize, u32), icon: &str) {
    if let Ok(mut icons) = last_window_icons().lock() {
        if icons.len() >= LAST_WINDOW_ICON_CAPACITY && !icons.contains_key(&key) {
            icons.clear();
        }
        icons.insert(key, icon.to_string());
    }
}

/// Icon URL (`""` for no icon) for a taskbar window. The PNG lives in the shared icon store.
pub(super) fn window_icon_url(
    hwnd: HWND,
    process_id: u32,
    process_path: Option<&Path>,
) -> Result<String, String> {
    let key = (hwnd.0 as isize, process_id);
    let skip = hung_icon_backoff()
        .lock()
        .map(|backoff| backoff.should_skip(key.0, key.1, Instant::now()))
        .unwrap_or(false);
    if skip {
        // No WM_GETICON (up to 3 x 25 ms) and no icon-cache write: the retry after the
        // backoff resolves the real icon.
        let known = last_window_icons()
            .lock()
            .ok()
            .and_then(|icons| icons.get(&key).cloned());
        if let Some(known) = known {
            return Ok(known);
        }
        let fallback = match process_path {
            Some(path) => file_icon_url(path).unwrap_or_else(|_| NO_ICON_URL.to_string()),
            None => NO_ICON_URL.to_string(),
        };
        remember_window_icon(key, &fallback);
        return Ok(fallback);
    }

    let (icon_identity, resolved_now, unresponsive) = cached_icon_identity(hwnd, process_id);
    if resolved_now {
        if let Ok(mut backoff) = hung_icon_backoff().lock() {
            if unresponsive {
                backoff.record_unresponsive(key.0, key.1, Instant::now());
            } else {
                backoff.record_responsive(key.0, key.1);
            }
        }
    }
    let result = window_icon_url_with_resolver(
        icon_store::global(),
        hwnd,
        process_path,
        icon_identity,
        |_hwnd, process_path, icon| {
            if let Some(icon) = icon {
                hicon::hicon_to_png(icon).map(Some)
            } else if let Some(process_path) = process_path {
                hicon::file_icon_png(process_path).map(Some)
            } else {
                Ok(None)
            }
        },
    );
    if let Ok(icon) = &result {
        remember_window_icon(key, icon);
    }
    result
}

/// Source-index lookup, then the resolver (no lock held), then store. `Ok(None)` from the
/// resolver means "no icon"; an error is cached negatively and returned once.
fn window_icon_url_with_resolver<F>(
    store: &IconStore,
    hwnd: HWND,
    process_path: Option<&Path>,
    icon_identity: WindowIconIdentity,
    resolver: F,
) -> Result<String, String>
where
    F: FnOnce(HWND, Option<&Path>, Option<HICON>) -> Result<Option<Vec<u8>>, String>,
{
    let key = window_icon_cache_key(hwnd, process_path, &icon_identity);
    if let icon_store::Lookup::Hit(cached) = store.lookup(IconSource::Window, &key) {
        return Ok(icon_store::url_or_empty(cached.as_ref()));
    }

    match resolver(hwnd, process_path, icon_identity.hicon()) {
        Ok(png) => {
            let icon = store.store(IconSource::Window, key, png);
            Ok(icon_store::url_or_empty(icon.as_ref()))
        }
        Err(error) => {
            store.store(IconSource::Window, key, None);
            Err(error)
        }
    }
}

fn window_icon_cache_key(
    hwnd: HWND,
    process_path: Option<&Path>,
    icon_identity: &WindowIconIdentity,
) -> String {
    let path = process_path
        .map(|path| path.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mut key = String::with_capacity(path.len() + 64);
    let _ = write!(
        &mut key,
        "{}|{}|{}",
        hwnd.0 as usize,
        path,
        icon_identity.cache_token()
    );
    key
}

#[derive(Clone, Copy)]
enum WindowIconIdentity {
    Icon(HICON),
    Missing,
}

impl WindowIconIdentity {
    fn hicon(self) -> Option<HICON> {
        match self {
            Self::Icon(icon) => Some(icon),
            Self::Missing => None,
        }
    }

    fn cache_token(self) -> String {
        match self {
            Self::Icon(icon) => format!("icon:{:p}", icon.0),
            Self::Missing => "icon:none".to_string(),
        }
    }
}

/// Resolved `WM_GETICON` identity as plain data (`HICON` is not `Send`): the handle address, if any.
type CachedIconIdentity = Option<isize>;

static WM_GETICON_CACHE: OnceLock<Mutex<WmGetIconCache<CachedIconIdentity>>> = OnceLock::new();

fn wm_geticon_cache() -> &'static Mutex<WmGetIconCache<CachedIconIdentity>> {
    WM_GETICON_CACHE.get_or_init(|| Mutex::new(WmGetIconCache::new()))
}

/// NAMECHANGE for this window: its icon may have changed, so the next scan asks again.
pub(super) fn invalidate_wm_geticon(hwnd: isize) {
    wm_geticon_cache().lock_or_recover().invalidate_hwnd(hwnd);
}

/// Drops entries of windows that are gone (called once per scan with the listed windows).
pub(super) fn prune_wm_geticon_cache(live: &HashSet<isize>) {
    wm_geticon_cache().lock_or_recover().retain_hwnds(live);
}

/// `WM_GETICON` identity through the per-(hwnd, pid) cache (refreshed every 10 s or on NAMECHANGE).
/// Returns `(identity, resolved this call, window failed to answer in time)`. An unresponsive
/// result is never kept, so the hung-window backoff alone decides when to ask again.
fn cached_icon_identity(hwnd: HWND, process_id: u32) -> (WindowIconIdentity, bool, bool) {
    let hwnd_value = hwnd.0 as isize;
    let to_identity = |handle: CachedIconIdentity| match handle {
        Some(address) => WindowIconIdentity::Icon(HICON(address as *mut _)),
        None => WindowIconIdentity::Missing,
    };
    // Lock only for the lookup and the store: the `SendMessageTimeout` resolve runs unlocked so the
    // native-hook thread's NAMECHANGE invalidate never blocks behind a scan.
    let fresh =
        wm_geticon_cache()
            .lock_or_recover()
            .get_fresh(hwnd_value, process_id, Instant::now());
    let observed_generation = match fresh {
        Ok(handle) => return (to_identity(handle), false, false),
        Err(generation) => generation,
    };
    let (identity, unresponsive) = taskbar_icon_identity(hwnd);
    let handle: CachedIconIdentity = identity.hicon().map(|icon| icon.0 as isize);
    {
        let mut cache = wm_geticon_cache().lock_or_recover();
        if unresponsive {
            cache.invalidate_hwnd(hwnd_value);
        } else {
            cache.insert(
                hwnd_value,
                process_id,
                Instant::now(),
                handle,
                observed_generation,
            );
        }
    }
    (to_identity(handle), true, unresponsive)
}

/// Returns the identity and whether the window failed to answer `WM_GETICON` in time.
fn taskbar_icon_identity(hwnd: HWND) -> (WindowIconIdentity, bool) {
    let (handle, unresponsive) = taskbar_icon_handle(hwnd);
    (
        handle
            .map(WindowIconIdentity::Icon)
            .unwrap_or(WindowIconIdentity::Missing),
        unresponsive,
    )
}

fn taskbar_icon_handle(hwnd: HWND) -> (Option<HICON>, bool) {
    let mut unresponsive = false;
    for icon_kind in [ICON_SMALL2, ICON_SMALL, ICON_BIG] {
        match taskbar_icon_handle_with_timeout(hwnd, icon_kind as usize) {
            IconLookup::Found(icon) => return (Some(icon), false),
            IconLookup::Unavailable => continue,
            IconLookup::Unresponsive => {
                unresponsive = true;
                break;
            }
        }
    }

    for class_index in [GCLP_HICONSM, GCLP_HICON] {
        let icon_value = unsafe { GetClassLongPtrW(hwnd, class_index) };
        let icon = HICON(icon_value as *mut _);
        if !icon.0.is_null() {
            return (Some(icon), unresponsive);
        }
    }

    (None, unresponsive)
}

enum IconLookup {
    Found(HICON),
    Unavailable,
    Unresponsive,
}

fn taskbar_icon_handle_with_timeout(hwnd: HWND, icon_kind: usize) -> IconLookup {
    let mut result = 0usize;
    let status = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(icon_kind),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            WM_GETICON_TIMEOUT_MS,
            Some(&mut result),
        )
    };

    if status.0 == 0 {
        return IconLookup::Unresponsive;
    }

    let icon = HICON(result as *mut _);
    if icon.0.is_null() {
        IconLookup::Unavailable
    } else {
        IconLookup::Found(icon)
    }
}

/// PNG bytes of the small shell icon for `path` (no caching; callers go through the icon store).
pub(super) fn file_icon_png(path: &Path) -> Result<Vec<u8>, String> {
    hicon::file_icon_png(path)
}

/// Icon URL for `path` through the shared store (window namespace, keyed by lowercase path).
fn file_icon_url(path: &Path) -> Result<String, String> {
    let png = hicon::file_icon_png(path)?;
    Ok(icon_store::url_or_empty(
        icon_store::global().intern_png(png).as_ref(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn source_helper_keeps_resolution_outside_lock() {
        let store = IconStore::new(1024 * 1024);
        let calls = AtomicUsize::new(0);
        let result = window_icon_url_with_resolver(
            &store,
            HWND(1 as *mut _),
            None,
            WindowIconIdentity::Missing,
            |_, _, _| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(Some(vec![0x89, b'P', b'N', b'G', 1]))
            },
        );

        let url = result.expect("resolved");
        assert!(url.starts_with(icon_store::ICON_ORIGIN), "{url}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn resolver_without_an_icon_yields_the_empty_url_and_is_cached() {
        let store = IconStore::new(1024 * 1024);
        let calls = AtomicUsize::new(0);
        for _ in 0..2 {
            let url = window_icon_url_with_resolver(
                &store,
                HWND(3 as *mut _),
                None,
                WindowIconIdentity::Missing,
                |_, _, _| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(None)
                },
            );
            assert_eq!(url.as_deref(), Ok(NO_ICON_URL));
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1, "negative result is cached");
    }

    #[test]
    fn resolver_error_is_returned_once_then_served_from_the_negative_cache() {
        let store = IconStore::new(1024 * 1024);
        let first = window_icon_url_with_resolver(
            &store,
            HWND(5 as *mut _),
            None,
            WindowIconIdentity::Missing,
            |_, _, _| Err("extraction failed".to_string()),
        );
        assert_eq!(first, Err("extraction failed".to_string()));
        let second = window_icon_url_with_resolver(
            &store,
            HWND(5 as *mut _),
            None,
            WindowIconIdentity::Missing,
            |_, _, _| panic!("negative cache must skip the resolver"),
        );
        assert_eq!(second.as_deref(), Ok(NO_ICON_URL));
    }

    #[test]
    fn cache_key_changes_with_icon_identity() {
        let hwnd = HWND(7 as *mut _);
        let path = Some(Path::new("C:/Windows/explorer.exe"));
        let missing = window_icon_cache_key(hwnd, path, &WindowIconIdentity::Missing);
        let icon_a =
            window_icon_cache_key(hwnd, path, &WindowIconIdentity::Icon(HICON(1 as *mut _)));
        let icon_b =
            window_icon_cache_key(hwnd, path, &WindowIconIdentity::Icon(HICON(2 as *mut _)));

        assert_ne!(missing, icon_a);
        assert_ne!(icon_a, icon_b);
    }

    #[test]
    fn cache_hit_skips_resolution_even_with_icon_identity() {
        let store = IconStore::new(1024 * 1024);
        let hwnd = HWND(11 as *mut _);
        let key = window_icon_cache_key(hwnd, None, &WindowIconIdentity::Missing);
        let cached = store
            .store(IconSource::Window, key, Some(vec![0x89, b'P', 1, 2]))
            .expect("cached icon");

        let calls = AtomicUsize::new(0);
        let result = window_icon_url_with_resolver(
            &store,
            hwnd,
            None,
            WindowIconIdentity::Missing,
            |_, _, _| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(Some(vec![1, 2, 3]))
            },
        );

        assert_eq!(result.as_deref(), Ok(cached.url()));
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}
