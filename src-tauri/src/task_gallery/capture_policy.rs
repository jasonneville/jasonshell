//! Std-only policy for the gallery thumbnail sync (H8, NAT-08).

/// GDI capture + PNG encode only when the live DWM thumbnail is unavailable, or the source is
/// minimized (DWM thumbnails of minimized windows are blank).
pub fn should_capture(live_registered: bool, is_minimized: bool) -> bool {
    !live_registered || is_minimized
}

/// Identity reuse: `probe` (the expensive OpenProcess path) runs only on a cache miss. A successful
/// probe is stored once; a failed probe is returned and never stored.
pub fn resolve_identity<I: Clone>(
    cached: Option<I>,
    probe: impl FnOnce() -> Result<I, String>,
    store: impl FnOnce(&I),
) -> Result<I, String> {
    if let Some(hit) = cached {
        return Ok(hit);
    }
    let fresh = probe()?;
    store(&fresh);
    Ok(fresh)
}
