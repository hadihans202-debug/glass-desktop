use std::{
    ffi::{CString, c_char, c_void},
    path::Path,
    ptr::{null, null_mut},
};
use windows::{
    Win32::{Foundation::*, Security::Credentials::*},
    core::{Result, w},
};

/// Scope the check to this app. No credential payload crosses the boundary.
#[derive(Clone, Copy)]
pub enum Service {
    Gemini,
    Covers,
}
pub fn configured(service: Service) -> Result<bool> {
    let target = match service {
        Service::Gemini => w!("GlassV2/Gemini"),
        Service::Covers => w!("GlassV2/SteamGridDB"),
    };
    let mut record = null_mut();
    // SAFETY: constant terminated name, one API-owned record, freed on success.
    unsafe {
        match CredReadW(target, CRED_TYPE_GENERIC, None, &mut record) {
            Ok(()) => {
                if !(*record).CredentialBlob.is_null() {
                    wipe(std::slice::from_raw_parts_mut(
                        (*record).CredentialBlob,
                        (*record).CredentialBlobSize as usize,
                    ));
                }
                CredFree(record.cast());
                Ok(true)
            }
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(false),
            Err(e) => Err(e),
        }
    }
}

#[link(name = "winsqlite3", kind = "raw-dylib")]
unsafe extern "C" {
    fn sqlite3_open_v2(
        file: *const c_char,
        db: *mut *mut c_void,
        flags: i32,
        vfs: *const c_char,
    ) -> i32;
    fn sqlite3_close(db: *mut c_void) -> i32;
    fn sqlite3_prepare_v2(
        db: *mut c_void,
        sql: *const c_char,
        len: i32,
        stmt: *mut *mut c_void,
        tail: *mut *const c_char,
    ) -> i32;
    fn sqlite3_step(stmt: *mut c_void) -> i32;
    fn sqlite3_column_int64(stmt: *mut c_void, column: i32) -> i64;
    fn sqlite3_finalize(stmt: *mut c_void) -> i32;
}
/// Read the schema version of an approved local database without modifying it.
pub fn schema_version(path: &Path) -> Result<i64> {
    if !path.to_str().is_some_and(local_path) {
        return Err(E_INVALIDARG.into());
    }
    let canonical = path.canonicalize().map_err(|_| E_FAIL)?;
    let text = canonical.to_str().ok_or(E_INVALIDARG)?;
    let local = without_prefix(text);
    if !local_path(local) {
        return Err(E_INVALIDARG.into());
    }
    let file = CString::new(local).map_err(|_| E_INVALIDARG)?;
    let mut db = null_mut();
    let mut stmt = null_mut();
    // SAFETY: immutable strings, read-only open, fixed single-column statement,
    // finalized before closing the database on every return path.
    unsafe {
        let opened = sqlite3_open_v2(file.as_ptr(), &mut db, 1, null());
        let value = if opened == 0
            && sqlite3_prepare_v2(
                db,
                c"PRAGMA user_version".as_ptr(),
                -1,
                &mut stmt,
                null_mut(),
            ) == 0
            && sqlite3_step(stmt) == 100
        {
            Some(sqlite3_column_int64(stmt, 0))
        } else {
            None
        };
        if !stmt.is_null() {
            sqlite3_finalize(stmt);
        }
        if !db.is_null() {
            sqlite3_close(db);
        }
        value.ok_or(E_FAIL.into())
    }
}
fn without_prefix(s: &str) -> &str {
    s.strip_prefix(r"\\?\").unwrap_or(s)
}
fn local_path(text: &str) -> bool {
    text.get(..3)
        .is_some_and(|p| p.eq_ignore_ascii_case("C:\\"))
}
#[test]
fn reject_remote() {
    assert_eq!(without_prefix(r"\\?\C:\cache.db"), r"C:\cache.db");
    assert!(!local_path(without_prefix(r"\\?\UNC\example\cache.db")));
    assert!(local_path("C:\\cache.db"));
    assert!(!local_path("relative.db"));
    assert!(!local_path("//server/db"));
}

fn wipe(bytes: &mut [u8]) {
    for b in bytes {
        // SAFETY: exclusive writable byte, volatile so the clear survives optimization.
        unsafe {
            std::ptr::write_volatile(b, 0);
        }
    }
}
#[test]
fn clear_credential_buffer() {
    let mut fixture = [1, 2, 3, 4];
    wipe(&mut fixture);
    assert_eq!(fixture, [0; 4]);
    wipe(&mut []);
}
