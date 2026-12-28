//! Windows' own light / dark choice, for parts that follow it (the bar's light pills).
use windows::{
    Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
    core::{PCWSTR, w},
};

/// One Personalize switch; on when unset, as Windows.
fn switch(name: PCWSTR) -> bool {
    let mut value = 1u32;
    let mut size = 4u32;
    // SAFETY: one typed DWORD from a fixed HKCU key into a stack value.
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            name,
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut value).cast()),
            Some(&mut size),
        )
    };
    read.is_err() || value != 0
}
/// Apps use the light theme (Personalize AppsUseLightTheme).
pub fn apps_light() -> bool {
    switch(w!("AppsUseLightTheme"))
}
/// Windows' own "Transparency effects" switch.
pub fn transparency() -> bool {
    switch(w!("EnableTransparency"))
}
