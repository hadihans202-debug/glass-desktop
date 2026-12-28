//! A game's FPS cap in the NVIDIA driver's own profile for its exe ("Frame Rate Limiter"),
//! through `nvapi64.dll` from System32 (loaded for one call and freed). Only that one setting of
//! that one profile is ever written. Fails while the NVIDIA chip is off (Eco): keep what was
//! to be restored and try again later. No code goes into the game.
use std::ffi::c_void;
use windows::{
    Win32::{
        Foundation::{FreeLibrary, HMODULE},
        System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    },
    core::{s, w},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// No NVIDIA driver, or the chip is off.
    Unavailable,
    /// The driver wants an administrator to save.
    NeedsAdmin,
    /// Not a plain `name.exe`, or a cap outside 0..=1023.
    Refused,
    Failed(i32),
}
type Handle = *mut c_void;
/// NvAPI_UnicodeString.
type Text = [u16; 2048];
const FRL: u32 = 0x1083_5002;
/// NVIDIA's own top for the setting; 0 is off.
pub const MOST: u32 = 1023;
const INVALID_PRIVILEGE: i32 = -137;
const SETTING_NOT_FOUND: i32 = -160;
const NOT_FOUND: i32 = -166;

#[repr(C)]
struct Binary {
    length: u32,
    data: [u8; 4096],
}
/// NVDRS_SETTING v1: the two value unions are as large as their binary form; a number is the
/// first four bytes (`length`).
#[repr(C)]
struct Setting {
    version: u32,
    name: Text,
    id: u32,
    kind: u32,
    location: u32,
    current_predefined: u32,
    predefined_valid: u32,
    predefined: Binary,
    current: Binary,
}
/// NVDRS_PROFILE v1.
#[repr(C)]
struct Profile {
    version: u32,
    name: Text,
    gpu_support: u32,
    is_predefined: u32,
    apps: u32,
    settings: u32,
}
/// NVDRS_APPLICATION v1.
#[repr(C)]
struct Application {
    version: u32,
    is_predefined: u32,
    name: Text,
    friendly: Text,
    launcher: Text,
}
const fn version<T>(v: u32) -> u32 {
    size_of::<T>() as u32 | v << 16
}
/// A new all-zero record on the heap (these are too big for a stack).
fn zeroed<T>() -> Box<T> {
    // SAFETY: only used for the three records above, plain numbers for which zero is valid.
    unsafe { Box::<T>::new_zeroed().assume_init() }
}
/// A game's file name and nothing else: no path, no odd characters.
pub fn valid_exe(name: &str) -> bool {
    name.len() <= 100
        && name.len() > 4
        && name.to_ascii_lowercase().ends_with(".exe")
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || " -_.()".contains(c))
}
fn text(s: &str) -> Box<Text> {
    let mut out: Box<Text> = zeroed();
    for (to, from) in out.iter_mut().take(2047).zip(s.encode_utf16()) {
        *to = from;
    }
    out
}

/// One loaded and initialized nvapi with a settings session; dropped: unloaded and freed.
struct Driver {
    module: HMODULE,
    query: unsafe extern "C" fn(u32) -> *const c_void,
    session: Handle,
    initialized: bool,
}
impl Drop for Driver {
    fn drop(&mut self) {
        // SAFETY: the session and library opened by `open`, each released once, in order.
        unsafe {
            if !self.session.is_null()
                && let Ok(destroy) = self.get::<unsafe extern "C" fn(Handle) -> i32>(0xDAD9_CFF8)
            {
                destroy(self.session);
            }
            if self.initialized
                && let Ok(unload) = self.get::<unsafe extern "C" fn() -> i32>(0xD22B_DD7E)
            {
                unload();
            }
            let _ = FreeLibrary(self.module);
        }
    }
}
fn check(status: i32) -> Result<(), Fault> {
    match status {
        0 => Ok(()),
        INVALID_PRIVILEGE => Err(Fault::NeedsAdmin),
        // Library not found, not initialized, no NVIDIA device (the chip is off).
        -2 | -4 | -6 => Err(Fault::Unavailable),
        other => Err(Fault::Failed(other)),
    }
}
impl Driver {
    /// # Safety
    /// `F` is the function pointer type the public header gives for `id`.
    unsafe fn get<F: Copy>(&self, id: u32) -> Result<F, Fault> {
        // SAFETY: nvapi's one export; a null answer means it does not have the function.
        unsafe {
            let at = (self.query)(id);
            if at.is_null() {
                return Err(Fault::Unavailable);
            }
            Ok(std::mem::transmute_copy::<*const c_void, F>(&at))
        }
    }
    fn open() -> Result<Self, Fault> {
        // SAFETY: loaded from System32 only; the export's signature is NVIDIA's.
        unsafe {
            let module = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                .map_err(|_| Fault::Unavailable)?;
            let Some(export) = GetProcAddress(module, s!("nvapi_QueryInterface")) else {
                let _ = FreeLibrary(module);
                return Err(Fault::Unavailable);
            };
            let mut driver = Self {
                module,
                query: std::mem::transmute::<
                    unsafe extern "system" fn() -> isize,
                    unsafe extern "C" fn(u32) -> *const c_void,
                >(export),
                session: std::ptr::null_mut(),
                initialized: false,
            };
            check(driver.get::<unsafe extern "C" fn() -> i32>(0x0150_E828)?())?;
            driver.initialized = true;
            let create: unsafe extern "C" fn(*mut Handle) -> i32 = driver.get(0x0694_D52E)?;
            check(create(&mut driver.session))?;
            let load: unsafe extern "C" fn(Handle) -> i32 = driver.get(0x375D_BD6B)?;
            check(load(driver.session))?;
            Ok(driver)
        }
    }
    /// The driver's own profile for this exe, if it has one.
    fn find(&self, exe: &str) -> Result<Option<Handle>, Fault> {
        type Find = unsafe extern "C" fn(Handle, *mut u16, *mut Handle, *mut Application) -> i32;
        let mut name = text(exe);
        let mut app: Box<Application> = zeroed();
        app.version = version::<Application>(1);
        let mut profile = std::ptr::null_mut();
        // SAFETY: a versioned record and a full-size name buffer.
        let status = unsafe {
            self.get::<Find>(0xEEE5_66B2)?(self.session, name.as_mut_ptr(), &mut profile, &mut *app)
        };
        if status == NOT_FOUND {
            return Ok(None);
        }
        check(status).map(|()| Some(profile))
    }
    /// A profile of our own for an exe the driver does not know.
    fn create(&self, exe: &str) -> Result<Handle, Fault> {
        type MakeProfile = unsafe extern "C" fn(Handle, *mut Profile, *mut Handle) -> i32;
        type MakeApp = unsafe extern "C" fn(Handle, Handle, *mut Application) -> i32;
        let mut info: Box<Profile> = zeroed();
        info.version = version::<Profile>(1);
        info.name = *text(&format!("Glass {exe}"));
        let mut app: Box<Application> = zeroed();
        app.version = version::<Application>(1);
        app.name = *text(exe);
        let mut profile = std::ptr::null_mut();
        // SAFETY: versioned records filled above.
        unsafe {
            check(self.get::<MakeProfile>(0xCC17_6068)?(
                self.session,
                &mut *info,
                &mut profile,
            ))?;
            check(self.get::<MakeApp>(0x4347_A9DE)?(
                self.session,
                profile,
                &mut *app,
            ))?;
        }
        Ok(profile)
    }
    /// The cap this profile itself sets; None when it sets none (a global one is not ours).
    fn read(&self, profile: Handle) -> Result<Option<u32>, Fault> {
        type Get = unsafe extern "C" fn(Handle, Handle, u32, *mut Setting) -> i32;
        let mut setting: Box<Setting> = zeroed();
        setting.version = version::<Setting>(1);
        // SAFETY: a versioned record of the header's size.
        let status =
            unsafe { self.get::<Get>(0x73BF_8338)?(self.session, profile, FRL, &mut *setting) };
        if status == SETTING_NOT_FOUND {
            return Ok(None);
        }
        check(status)?;
        Ok((setting.location == 0).then_some(setting.current.length))
    }
    fn write(&self, profile: Handle, fps: Option<u32>) -> Result<(), Fault> {
        type Set = unsafe extern "C" fn(Handle, Handle, *mut Setting) -> i32;
        type Delete = unsafe extern "C" fn(Handle, Handle, u32) -> i32;
        type Save = unsafe extern "C" fn(Handle) -> i32;
        // SAFETY: as above; only the frame rate limiter of this one profile changes.
        unsafe {
            match fps {
                Some(fps) => {
                    let mut setting: Box<Setting> = zeroed();
                    setting.version = version::<Setting>(1);
                    setting.id = FRL;
                    setting.current.length = fps;
                    check(self.get::<Set>(0x577D_D202)?(
                        self.session,
                        profile,
                        &mut *setting,
                    ))?;
                }
                None => {
                    let status = self.get::<Delete>(0xE4A2_6362)?(self.session, profile, FRL);
                    if status != SETTING_NOT_FOUND {
                        check(status)?;
                    }
                }
            }
            check(self.get::<Save>(0xFCBC_7E14)?(self.session))
        }
    }
}

/// The cap set for this exe's profile now (0: off), None when it has none. Reads only. Keep it
/// to put back later.
pub fn cap(exe: &str) -> Result<Option<u32>, Fault> {
    if !valid_exe(exe) {
        return Err(Fault::Refused);
    }
    let driver = Driver::open()?;
    match driver.find(exe)? {
        Some(profile) => driver.read(profile),
        None => Ok(None),
    }
}
/// Sets this exe's cap, or with None takes our setting out again, and saves.
pub fn set_cap(exe: &str, fps: Option<u32>) -> Result<(), Fault> {
    if !valid_exe(exe) || fps.is_some_and(|f| f > MOST) {
        return Err(Fault::Refused);
    }
    // Tests never change the driver.
    if cfg!(test) {
        return Err(Fault::Unavailable);
    }
    let driver = Driver::open()?;
    let profile = match driver.find(exe)? {
        Some(profile) => profile,
        None if fps.is_none() => return Ok(()),
        None => driver.create(exe)?,
    };
    driver.write(profile, fps)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn records_have_the_headers_sizes_and_only_plain_names_pass() {
        assert_eq!(size_of::<Setting>(), 12320);
        assert_eq!(size_of::<Profile>(), 4116);
        assert_eq!(size_of::<Application>(), 12296);
        assert_eq!(version::<Setting>(1), 0x0001_3020);
        assert!(valid_exe("Game (x64)_v1.2.exe") && valid_exe("A.EXE"));
        for junk in [
            "",
            ".exe",
            "game",
            r"C:\game.exe",
            "a/b.exe",
            "a\nb.exe",
            "x\".exe",
        ] {
            assert!(!valid_exe(junk), "{junk:?}");
        }
        assert!(!valid_exe(&format!("{}.exe", "a".repeat(100))));
        assert_eq!(set_cap(r"..\x.exe", Some(60)), Err(Fault::Refused));
        assert_eq!(set_cap("x.exe", Some(5000)), Err(Fault::Refused));
        assert_eq!(set_cap("x.exe", Some(60)), Err(Fault::Unavailable), "test");
    }
    /// With `GLASS_NVIDIA_CHECK=1`: asks the real driver about a made-up exe. Reads only; it
    /// shows that the driver takes these calls and record versions.
    #[test]
    fn the_driver_takes_our_read_calls() {
        if std::env::var_os("GLASS_NVIDIA_CHECK").is_none() {
            return;
        }
        match Driver::open() {
            Err(fault) => println!("nvapi did not open: {fault:?}"),
            Ok(driver) => {
                let exe = "glass-no-such-game-7f3a.exe";
                println!("made-up exe: {:?}", driver.find(exe).map(|p| p.is_some()));
                // The driver's base profile always exists: a real GetSetting.
                type Base = unsafe extern "C" fn(Handle, *mut Handle) -> i32;
                let mut base = std::ptr::null_mut();
                // SAFETY: the header's signature and a local out handle.
                let status = unsafe {
                    driver
                        .get::<Base>(0xDA84_66A0)
                        .map(|f| f(driver.session, &mut base))
                };
                println!("base profile: {status:?}");
                println!("base cap: {:?}", driver.read(base));
            }
        }
    }
}
