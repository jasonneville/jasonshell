//! Store/MSIX app support (SB-05): AUMID validation, `shell:AppsFolder\<AUMID>` launch strings, and
//! the `FOLDERID_AppsFolder` enumeration used by the background app-index refresh.

pub(crate) const APPS_FOLDER_PREFIX: &str = r"shell:AppsFolder\";
const MAX_AUMID_LEN: usize = 256;

/// Allows only the characters real package and desktop AUMIDs use, so a value can never smuggle a
/// path separator, drive, protocol, or traversal segment into `shell:AppsFolder\<AUMID>`.
pub(crate) fn is_valid_aumid(aumid: &str) -> bool {
    !aumid.is_empty()
        && aumid.len() <= MAX_AUMID_LEN
        && !aumid.contains("..")
        && aumid
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '!' | '-'))
}

pub(crate) fn apps_folder_launch_string(aumid: &str) -> Option<String> {
    is_valid_aumid(aumid).then(|| format!("{APPS_FOLDER_PREFIX}{aumid}"))
}

/// True when `path` has the `shell:AppsFolder\` prefix (case-insensitive); says nothing about validity.
pub(crate) fn is_apps_folder_path(path: &str) -> bool {
    path.get(..APPS_FOLDER_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(APPS_FOLDER_PREFIX))
}

/// The AUMID of a well-formed `shell:AppsFolder\<valid AUMID>` target.
pub(crate) fn apps_folder_aumid(path: &str) -> Option<&str> {
    if !is_apps_folder_path(path) {
        return None;
    }
    let aumid = &path[APPS_FOLDER_PREFIX.len()..];
    is_valid_aumid(aumid).then_some(aumid)
}

#[cfg(target_os = "windows")]
pub(super) use windows_impl::{enumerate_apps_folder, ComScope};

#[cfg(not(target_os = "windows"))]
pub(super) fn enumerate_apps_folder() -> Vec<(String, String)> {
    Vec::new()
}

#[cfg(target_os = "windows")]
mod windows_impl {
    use windows::core::{Interface, GUID, PWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::{
        CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{
        FOLDERID_AppsFolder, IEnumShellItems, IShellItem, IShellItem2, SHGetKnownFolderItem,
        BHID_EnumItems, KF_FLAG_DEFAULT, SIGDN_NORMALDISPLAY,
    };

    const MAX_APPS_FOLDER_ITEMS: usize = 4_000;

    /// `System.AppUserModel.ID` (kept local: the constant lives behind an extra windows feature).
    pub(super) const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };

    /// Balanced COM apartment init; nesting on one thread is cheap, so a refresh holds one scope and
    /// per-shortcut resolves reuse it.
    pub(crate) struct ComScope {
        initialized: bool,
    }

    impl ComScope {
        pub(crate) fn enter() -> Self {
            // SAFETY: balanced with `CoUninitialize` in `Drop` only when the call succeeded.
            let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
            Self { initialized }
        }
    }

    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.initialized {
                // SAFETY: paired with the successful `CoInitializeEx` in `enter`.
                unsafe { CoUninitialize() };
            }
        }
    }

    /// Frees a COM-allocated wide string and returns its trimmed text.
    pub(super) fn take_pwstr(value: PWSTR) -> Option<String> {
        if value.is_null() {
            return None;
        }
        // SAFETY: shell APIs return a NUL-terminated CoTaskMem string that is freed exactly once here.
        let text = unsafe { value.to_string() }.ok();
        unsafe { CoTaskMemFree(Some(value.0.cast())) };
        text.map(|text| text.trim().to_string())
            .filter(|text| !text.is_empty())
    }

    /// `System.AppUserModel.ID` of a shell link, via its property store.
    pub(crate) fn link_aumid(link: &impl Interface) -> Option<String> {
        use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
        let store: IPropertyStore = link.cast().ok()?;
        // SAFETY: plain COM getter on a live property store; the PROPVARIANT is owned and dropped here.
        let value = unsafe { store.GetValue(&PKEY_APP_USER_MODEL_ID) }.ok()?;
        let text = unsafe { PropVariantToStringAlloc(&value) }.ok()?;
        take_pwstr(text)
    }

    /// `(display name, AUMID)` for every AppsFolder item that carries an AUMID. Caller must hold a
    /// `ComScope`. Any COM failure yields what was read so far.
    pub(crate) fn enumerate_apps_folder() -> Vec<(String, String)> {
        let mut found = Vec::new();
        // SAFETY: standard shell item enumeration; every returned PWSTR is freed by `take_pwstr`.
        unsafe {
            let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(
                &FOLDERID_AppsFolder,
                KF_FLAG_DEFAULT,
                None,
            ) else {
                return found;
            };
            let Ok(items) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems)
            else {
                return found;
            };
            loop {
                let mut batch: [Option<IShellItem>; 1] = [None];
                let mut fetched = 0_u32;
                if items.Next(&mut batch, Some(&mut fetched)).is_err() || fetched == 0 {
                    break;
                }
                let Some(item) = batch[0].take() else {
                    break;
                };
                let name = item
                    .GetDisplayName(SIGDN_NORMALDISPLAY)
                    .ok()
                    .and_then(take_pwstr);
                let aumid = item
                    .cast::<IShellItem2>()
                    .ok()
                    .and_then(|item| item.GetString(&PKEY_APP_USER_MODEL_ID).ok())
                    .and_then(take_pwstr);
                if let (Some(name), Some(aumid)) = (name, aumid) {
                    found.push((name, aumid));
                }
                if found.len() >= MAX_APPS_FOLDER_ITEMS {
                    break;
                }
            }
        }
        found
    }
}

#[cfg(target_os = "windows")]
pub(super) use windows_impl::link_aumid;
