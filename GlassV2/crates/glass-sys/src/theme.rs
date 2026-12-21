//! Windows' own light / dark choice, for parts that follow it (the bar's light pills).
use windows::{
    Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
    core::w,
};

/// Apps use the light theme (Personalize AppsUseLightTheme; light when unset, as Windows).
pub fn apps_light() -> bool {
    let mut value = 1u32;
    let mut size = 4u32;
    // SAFETY: one typed DWORD from a fixed HKCU key into a stack value.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    read.is_err() || value != 0
}
