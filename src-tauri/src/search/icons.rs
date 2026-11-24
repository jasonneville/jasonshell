use std::path::Path;

/// Icon URL for a search result path, through the shared icon store (search namespace).
pub(crate) fn icon_url_for_path(path: &Path) -> Option<String> {
    #[cfg(not(target_os = "windows"))]
    {
        let _ = path;
        None
    }

    #[cfg(target_os = "windows")]
    {
        use crate::icon_store::{self, IconRef, IconSource};
        let key = normalize_icon_cache_key(path)?;
        icon_store::global()
            .resolve(IconSource::Search, &key, || {
                crate::task_windows::shell_file_icon_png(path).ok()
            })
            .icon
            .as_ref()
            .map(IconRef::url_string)
    }
}

#[cfg(any(target_os = "windows", test))]
fn normalize_icon_cache_key(path: &Path) -> Option<String> {
    let as_text = path.as_os_str().to_string_lossy().trim().to_string();
    if as_text.is_empty() {
        return None;
    }
    Some(as_text.replace('/', r"\").to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::normalize_icon_cache_key;
    use std::path::Path;

    #[test]
    fn search_icon_keys_ignore_case_and_slash_style_and_reject_blank_paths() {
        assert_eq!(
            normalize_icon_cache_key(Path::new("C:/Apps/Code.EXE")),
            normalize_icon_cache_key(Path::new(r"c:\apps\code.exe"))
        );
        assert!(normalize_icon_cache_key(Path::new("  ")).is_none());
        assert!(normalize_icon_cache_key(Path::new("")).is_none());
    }
}
