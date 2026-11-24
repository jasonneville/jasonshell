use crate::icon_store::{self, IconSource, IconStore};
use crate::stack_popup::models::{StackItemIconResolution, StackItemIconResolutionBatch};
use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

pub(crate) const STACK_ICON_RESOLVE_BATCH_LIMIT: usize = 24;

pub(crate) fn resolve_stack_item_icons_for_paths(
    paths: Vec<String>,
) -> Result<StackItemIconResolutionBatch, String> {
    let started = Instant::now();
    let requested_count = paths.len();
    let batch = resolve_stack_item_icons_batch(paths, STACK_ICON_RESOLVE_BATCH_LIMIT);
    let truncated = batch.len() < requested_count;

    let mut cache_hits = 0usize;
    let mut cache_misses = 0usize;
    let mut items = Vec::with_capacity(batch.len());

    for path in batch {
        let resolution = resolve_stack_item_icon(&path);
        if resolution.cache_hit {
            cache_hits += 1;
        } else {
            cache_misses += 1;
        }
        items.push(resolution);
    }

    Ok(StackItemIconResolutionBatch {
        requested_count,
        resolved_count: items.len(),
        cache_hits,
        cache_misses,
        truncated,
        max_batch_size: STACK_ICON_RESOLVE_BATCH_LIMIT,
        total_duration_ms: started.elapsed().as_millis(),
        items,
    })
}

pub(crate) async fn resolve_stack_item_icons_for_paths_async(
    paths: Vec<String>,
) -> Result<StackItemIconResolutionBatch, String> {
    tauri::async_runtime::spawn_blocking(move || resolve_stack_item_icons_for_paths(paths))
        .await
        .map_err(|error| format!("Failed to join stack icon resolver: {error}"))?
}

pub(crate) fn resolve_stack_item_icons_batch(
    paths: Vec<String>,
    max_batch_size: usize,
) -> Vec<String> {
    let bounded_limit = max_batch_size.max(1);
    let mut seen = HashSet::new();
    let mut batch = Vec::with_capacity(paths.len().min(bounded_limit));

    for raw_path in paths {
        if batch.len() >= bounded_limit {
            break;
        }
        let normalized = normalize_icon_cache_key(&raw_path);
        if normalized.is_empty() || !seen.insert(normalized) {
            continue;
        }
        batch.push(raw_path);
    }

    batch
}

#[tracing::instrument(level = "debug", name = "stack_icon", skip_all)]
fn resolve_stack_item_icon(path: &str) -> StackItemIconResolution {
    let trimmed_path = path.trim().to_string();
    let started = Instant::now();
    if trimmed_path.is_empty() {
        return StackItemIconResolution {
            path: path.to_string(),
            icon_url: None,
            cache_hit: false,
            resolution_duration_ms: started.elapsed().as_millis(),
        };
    }

    let (icon_url, cache_hit) =
        resolve_stack_icon_url(icon_store::global(), &trimmed_path, shell_icon_png);

    StackItemIconResolution {
        path: trimmed_path,
        icon_url,
        cache_hit,
        resolution_duration_ms: started.elapsed().as_millis(),
    }
}

/// Icon URL for `path` through the shared icon store (stack namespace), extracting at most once.
pub(crate) fn stack_icon_url_for_path(path: &Path) -> Option<String> {
    let text = path.to_string_lossy();
    if text.trim().is_empty() {
        return None;
    }
    resolve_stack_icon_url(icon_store::global(), text.trim(), shell_icon_png).0
}

fn resolve_stack_icon_url<F>(store: &IconStore, path: &str, extractor: F) -> (Option<String>, bool)
where
    F: FnOnce(&str) -> Option<Vec<u8>>,
{
    let key = normalize_icon_cache_key(path);
    let resolved = store.resolve(IconSource::Stack, &key, || extractor(path));
    (
        resolved.icon.as_ref().map(icon_store::IconRef::url_string),
        resolved.cache_hit,
    )
}

fn normalize_icon_cache_key(path: &str) -> String {
    path.trim().replace('/', "\\").to_lowercase()
}

fn shell_icon_png(path: &str) -> Option<Vec<u8>> {
    crate::task_windows::shell_file_icon_png(Path::new(path)).ok()
}
