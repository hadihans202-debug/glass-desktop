//! Windows sends toast change events to Store apps only (`NotificationChanged` fails with
//! ERROR_NOT_FOUND for unpackaged Glass), and listing toasts costs ~150 ms. V1's answer
//! (Photos.Latest, L107): read the newest toast's number from Windows' own notification file,
//! read-only, a few times a second, and list toasts only when it moved.
use std::ffi::c_void;
use windows::{
    Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
    core::{s, w},
};
type Open = unsafe extern "system" fn(*const u8, *mut *mut c_void, i32, *const u8) -> i32;
type Prepare =
    unsafe extern "system" fn(*mut c_void, *const u8, i32, *mut *mut c_void, *mut *const u8) -> i32;
type Step = unsafe extern "system" fn(*mut c_void) -> i32;
type Column = unsafe extern "system" fn(*mut c_void, i32) -> i64;
type Proc = unsafe extern "system" fn() -> isize;
/// One open read-only statement on `wpndatabase.db`.
pub(crate) struct Probe {
    db: *mut c_void,
    st: *mut c_void,
    step: Step,
    column: Column,
    reset: Step,
    finalize: Step,
    close: Step,
}
impl Probe {
    pub(crate) fn open() -> Option<Self> {
        let file = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join(r"Microsoft\Windows\Notifications\wpndatabase.db");
        let uri = format!("file:{}?mode=ro\0", file.to_str()?.replace('\\', "/"));
        // SAFETY: winsqlite3 ships in System32; each export is cast to its documented C
        // signature. The statement and connection are closed in Drop or on failure here.
        unsafe {
            let lib =
                LoadLibraryExW(w!("winsqlite3.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let open =
                std::mem::transmute::<Proc, Open>(GetProcAddress(lib, s!("sqlite3_open_v2"))?);
            let prepare = std::mem::transmute::<Proc, Prepare>(GetProcAddress(
                lib,
                s!("sqlite3_prepare_v2"),
            )?);
            let mut p = Self {
                db: std::ptr::null_mut(),
                st: std::ptr::null_mut(),
                step: std::mem::transmute::<Proc, Step>(GetProcAddress(lib, s!("sqlite3_step"))?),
                column: std::mem::transmute::<Proc, Column>(GetProcAddress(
                    lib,
                    s!("sqlite3_column_int64"),
                )?),
                reset: std::mem::transmute::<Proc, Step>(GetProcAddress(lib, s!("sqlite3_reset"))?),
                finalize: std::mem::transmute::<Proc, Step>(GetProcAddress(
                    lib,
                    s!("sqlite3_finalize"),
                )?),
                close: std::mem::transmute::<Proc, Step>(GetProcAddress(lib, s!("sqlite3_close"))?),
            };
            // SQLITE_OPEN_READONLY | SQLITE_OPEN_URI
            let opened = open(uri.as_ptr(), &mut p.db, 0x1 | 0x40, std::ptr::null());
            let sql =
                c"SELECT MAX(Id), COUNT(*) FROM Notification WHERE Type NOT IN ('badge', 'tile')";
            if opened != 0
                || prepare(
                    p.db,
                    sql.as_ptr().cast(),
                    -1,
                    &mut p.st,
                    std::ptr::null_mut(),
                ) != 0
            {
                return None; // Drop closes what opened
            }
            Some(p)
        }
    }
    /// Newest toast number and toast count as one value, or None if the file can't be read.
    pub(crate) fn latest(&mut self) -> Option<i64> {
        // SAFETY: the statement is live until Drop; reset keeps it reusable.
        unsafe {
            let row = (self.step)(self.st) == 100; // SQLITE_ROW
            let k = row.then(|| (self.column)(self.st, 0) * 100_000 + (self.column)(self.st, 1));
            (self.reset)(self.st);
            k
        }
    }
}
impl Drop for Probe {
    fn drop(&mut self) {
        // SAFETY: both accept null; each handle is released once.
        unsafe {
            (self.finalize)(self.st);
            (self.close)(self.db);
        }
    }
}

#[test]
fn reads_windows_notification_file() {
    if let Some(mut p) = Probe::open() {
        let a = p.latest().expect("row");
        assert!(a >= 0);
        assert_eq!(p.latest(), Some(a));
    }
}
