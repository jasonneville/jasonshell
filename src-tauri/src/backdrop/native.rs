//! The Win32 side of the backdrop module: the facts the decision reads, the effect calls and the
//! lifecycle-message filter. Off Windows nothing can be applied.

use super::Backdrop;
use tauri::{window::Color, Runtime, WebviewWindow};

#[cfg(windows)]
pub(super) struct SystemFacts {
    pub build: u32,
    pub transparency_effects: bool,
    pub high_contrast: bool,
    pub battery_saver: bool,
    pub remote_session: bool,
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::sync::OnceLock;
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DwmSetWindowAttribute, DWMSBT_MAINWINDOW, DWMSBT_NONE,
        DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
        DWMWINDOWATTRIBUTE, DWM_SYSTEMBACKDROP_TYPE,
    };
    use windows::Win32::System::Power::{
        GetSystemPowerStatus, RegisterPowerSettingNotification, UnregisterPowerSettingNotification,
        HPOWERNOTIFY, SYSTEM_POWER_STATUS,
    };
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    };
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SystemParametersInfoW, DEVICE_NOTIFY_WINDOW_HANDLE, SM_REMOTESESSION,
        SPI_GETHIGHCONTRAST, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };

    /// `GUID_POWER_SAVING_STATUS`: Battery Saver turning on or off.
    const POWER_SAVING_STATUS: GUID = GUID::from_u128(0xe00958c0_c213_4ace_ac77_fecced2eeea5);

    const WM_SETTINGCHANGE: u32 = 0x001A;
    const WM_DISPLAYCHANGE: u32 = 0x007E;
    const WM_POWERBROADCAST: u32 = 0x0218;
    const WM_WTSSESSION_CHANGE: u32 = 0x02B1;
    const SPI_SETHIGHCONTRAST: usize = 0x0043;
    const PBT_APMPOWERSTATUSCHANGE: usize = 0x000A;
    const PBT_POWERSETTINGCHANGE: usize = 0x8013;
    /// `WTS_CONSOLE_CONNECT` ..= `WTS_REMOTE_DISCONNECT`: a remote session came or went.
    const SESSION_CONNECTION_CHANGES: std::ops::RangeInclusive<usize> = 1..=4;

    fn registry_text(root: HKEY, subkey: &str, name: &str) -> Option<String> {
        let subkey: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
        let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let mut buffer = [0u16; 64];
        let mut bytes = (buffer.len() * size_of::<u16>()) as u32;
        // SAFETY: the NUL-terminated names and the buffer outlive the call; `bytes` is the buffer's size.
        let status = unsafe {
            RegGetValueW(
                root,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if status.0 != 0 {
            return None;
        }
        let end = buffer.iter().position(|unit| *unit == 0)?;
        String::from_utf16(&buffer[..end]).ok()
    }

    fn registry_dword(root: HKEY, subkey: &str, name: &str) -> Option<u32> {
        let subkey: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
        let name: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
        let mut value = 0u32;
        let mut bytes = size_of::<u32>() as u32;
        // SAFETY: the NUL-terminated names outlive the call; `value` is a live u32 of `bytes` bytes.
        let status = unsafe {
            RegGetValueW(
                root,
                PCWSTR(subkey.as_ptr()),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_DWORD,
                None,
                Some(std::ptr::addr_of_mut!(value).cast()),
                Some(&mut bytes),
            )
        };
        (status.0 == 0).then_some(value)
    }

    /// The marketing-independent build number (`CurrentBuildNumber`), read once. 0 when unreadable, which
    /// the policy treats as too old for any effect.
    fn windows_build() -> u32 {
        static BUILD: OnceLock<u32> = OnceLock::new();
        *BUILD.get_or_init(|| {
            registry_text(
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
                "CurrentBuildNumber",
            )
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(0)
        })
    }

    fn transparency_effects() -> bool {
        // Absent means the default, which is on.
        registry_dword(
            HKEY_CURRENT_USER,
            r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize",
            "EnableTransparency",
        )
        .is_none_or(|value| value != 0)
    }

    fn high_contrast() -> bool {
        let mut contrast = HIGHCONTRASTW {
            cbSize: size_of::<HIGHCONTRASTW>() as u32,
            ..Default::default()
        };
        // SAFETY: `contrast` is a live HIGHCONTRASTW whose size is in `cbSize`, as the action requires.
        let queried = unsafe {
            SystemParametersInfoW(
                SPI_GETHIGHCONTRAST,
                size_of::<HIGHCONTRASTW>() as u32,
                Some(std::ptr::addr_of_mut!(contrast).cast::<c_void>()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        queried.is_ok() && contrast.dwFlags.contains(HCF_HIGHCONTRASTON)
    }

    fn battery_saver() -> bool {
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: `status` is a live SYSTEM_POWER_STATUS.
        unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.SystemStatusFlag == 1
    }

    pub(in super::super) fn system_facts() -> SystemFacts {
        SystemFacts {
            build: windows_build(),
            transparency_effects: transparency_effects(),
            high_contrast: high_contrast(),
            battery_saver: battery_saver(),
            // SAFETY: a plain metric query.
            remote_session: unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0,
        }
    }

    /// Whether a lifecycle-window message may have changed what the backdrop decision reads.
    ///
    /// # Safety
    /// For `WM_SETTINGCHANGE` with `wparam == 0`, `lparam` is zero or a NUL-terminated UTF-16 string, as
    /// the message is documented; the window procedure passes the message's own `lparam`.
    pub(crate) unsafe fn message_affects_backdrop(
        message: u32,
        wparam: usize,
        lparam: isize,
    ) -> bool {
        match message {
            WM_DISPLAYCHANGE => true,
            WM_SETTINGCHANGE => {
                wparam == SPI_SETHIGHCONTRAST
                    || (wparam == 0
                        && lparam != 0
                        // SAFETY: see the function's contract.
                        && unsafe { PCWSTR(lparam as *const u16).to_string() }
                            .is_ok_and(|name| name == "ImmersiveColorSet"))
            }
            WM_WTSSESSION_CHANGE => SESSION_CONNECTION_CHANGES.contains(&wparam),
            WM_POWERBROADCAST => {
                matches!(wparam, PBT_APMPOWERSTATUSCHANGE | PBT_POWERSETTINGCHANGE)
            }
            _ => false,
        }
    }

    /// Delivers `WM_POWERBROADCAST(PBT_POWERSETTINGCHANGE)` for Battery Saver to a window until dropped.
    pub(crate) struct PowerSettingNotification(HPOWERNOTIFY);

    impl PowerSettingNotification {
        pub(crate) fn register(hwnd: HWND) -> Option<Self> {
            // SAFETY: a window recipient registration; undone on drop, before the window is destroyed.
            unsafe {
                RegisterPowerSettingNotification(
                    HANDLE(hwnd.0),
                    &POWER_SAVING_STATUS,
                    DEVICE_NOTIFY_WINDOW_HANDLE,
                )
            }
            .ok()
            .map(Self)
        }
    }

    impl Drop for PowerSettingNotification {
        fn drop(&mut self) {
            // SAFETY: the handle came from RegisterPowerSettingNotification and is released once.
            let _ = unsafe { UnregisterPowerSettingNotification(self.0) };
        }
    }

    fn set_attribute<T>(
        hwnd: HWND,
        attribute: DWMWINDOWATTRIBUTE,
        value: &T,
    ) -> Result<(), String> {
        // SAFETY: `value` is a live `T` and the size passed is `T`'s, for the duration of the call.
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attribute,
                std::ptr::from_ref(value).cast(),
                size_of::<T>() as u32,
            )
        }
        .map_err(|error| error.to_string())
    }

    fn set_system_backdrop(hwnd: HWND, kind: DWM_SYSTEMBACKDROP_TYPE) -> Result<(), String> {
        set_attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, &kind)
    }

    /// The effect follows the theme mode (the tint's contrast gate assumes it): a failure here means the
    /// window must not get an effect at all.
    pub(super) fn sync_dark_mode(hwnd: HWND, dark: bool) -> Result<(), String> {
        set_attribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &windows::core::BOOL::from(dark),
        )
        .map_err(|error| format!("dark mode sync failed: {error}"))
    }

    pub(super) fn apply_system_backdrop(
        hwnd: HWND,
        kind: Backdrop,
        dark: bool,
    ) -> Result<(), String> {
        sync_dark_mode(hwnd, dark)?;
        let wanted = match kind {
            Backdrop::Mica => DWMSBT_MAINWINDOW,
            Backdrop::Acrylic => DWMSBT_TRANSIENTWINDOW,
            _ => return Err("not a system backdrop".into()),
        };
        set_system_backdrop(hwnd, wanted)?;
        // The call can succeed without taking effect on a build that ignores the attribute: read it back.
        let mut read = DWM_SYSTEMBACKDROP_TYPE(0);
        // SAFETY: `read` is a live DWM_SYSTEMBACKDROP_TYPE of the size passed.
        unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                std::ptr::addr_of_mut!(read).cast(),
                size_of::<DWM_SYSTEMBACKDROP_TYPE>() as u32,
            )
        }
        .map_err(|error| format!("backdrop read-back failed: {error}"))?;
        if read == wanted {
            Ok(())
        } else {
            Err("the system ignored the backdrop request".into())
        }
    }

    pub(super) fn clear_system_backdrop(hwnd: HWND) {
        let _ = set_system_backdrop(hwnd, DWMSBT_NONE);
    }
}

#[cfg(windows)]
pub(super) use win::system_facts;
#[cfg(windows)]
pub(crate) use win::{message_affects_backdrop, PowerSettingNotification};

#[cfg(windows)]
fn hwnd_of<R: Runtime>(
    window: &WebviewWindow<R>,
) -> Result<windows::Win32::Foundation::HWND, String> {
    crate::shell_windows::hwnd_from_tauri_window(window).map_err(|error| error.to_string())
}

/// Puts `kind` behind the window. The window must have been built transparent-capable.
pub(super) fn apply<R: Runtime>(
    window: &WebviewWindow<R>,
    kind: Backdrop,
    dark: bool,
) -> Result<(), String> {
    // The effect shows through a transparent web background only.
    window
        .set_background_color(Some(Color(0, 0, 0, 0)))
        .map_err(|error| format!("transparent background failed: {error}"))?;
    #[cfg(windows)]
    {
        let hwnd = hwnd_of(window)?;
        match kind {
            Backdrop::Acrylic | Backdrop::Mica => win::apply_system_backdrop(hwnd, kind, dark),
            Backdrop::BlurFallback => {
                win::sync_dark_mode(hwnd, dark)?;
                // `SetWindowCompositionAttribute` acrylic, with a nearly clear tint (it needs a nonzero alpha).
                window
                    .set_effects(
                        tauri::window::EffectsBuilder::new()
                            .effect(tauri::window::Effect::Acrylic)
                            .color(Color(0, 0, 0, 1))
                            .build(),
                    )
                    .map_err(|error| error.to_string())
            }
            Backdrop::Opaque => Err("opaque is not an effect".into()),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (kind, dark);
        Err("backdrops need Windows".into())
    }
}

/// Removes what `was` put behind the window and paints the window opaque again.
pub(super) fn clear<R: Runtime>(
    window: &WebviewWindow<R>,
    was: Backdrop,
    surface: Option<[u8; 3]>,
) {
    #[cfg(windows)]
    {
        if let Ok(hwnd) = hwnd_of(window) {
            win::clear_system_backdrop(hwnd);
        }
        if was == Backdrop::BlurFallback {
            let _ = window.set_effects(None::<tauri::utils::config::WindowEffectsConfig>);
        }
    }
    #[cfg(not(windows))]
    let _ = was;
    if let Some([red, green, blue]) = surface {
        let _ = window.set_background_color(Some(Color(red, green, blue, 255)));
    }
}
