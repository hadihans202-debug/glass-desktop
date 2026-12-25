//! The real transport: keys from Windows Credential Manager, HTTPS POST over WinHTTP to the
//! provider's fixed host and path, and the open windows' titles for the gate. Never used by tests.
//! A key goes only into a request header: never a URL, a log, an error or a file.
use crate::{
    AppNames, Fail, Format, LIMIT, Net, Provider, Title, gate::looks_like_key, key_targets,
};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM},
        Networking::WinHttp::*,
        Security::Credentials::*,
        UI::WindowsAndMessaging::{
            EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
        },
    },
    core::{BOOL, HSTRING, PCWSTR, w},
};

pub struct Live(pub AppNames);

impl Net for Live {
    fn has_key(&self, p: &Provider) -> bool {
        key(p).is_some_and(|mut k| {
            k.fill(0);
            true
        })
    }

    fn post(&mut self, p: &Provider, body: &str, timeout: Duration) -> Result<Vec<u8>, Fail> {
        let mut key = key(p).ok_or(Fail::NoKey)?;
        let name = match p.format {
            Format::Gemini => "x-goog-api-key: ",
            Format::OpenAi => "Authorization: Bearer ",
        };
        let mut header: Vec<u16> = format!("Content-Type: application/json\r\n{name}")
            .encode_utf16()
            .chain(key.iter().map(|&b| u16::from(b)))
            .collect();
        key.fill(0);
        let r = https_post("Glass", p.host, p.path, &header, body.as_bytes(), timeout);
        header.fill(0);
        r
    }

    fn window_titles(&self) -> Vec<Title> {
        unsafe extern "system" fn visit(h: HWND, p: LPARAM) -> BOOL {
            // SAFETY: EnumWindows is synchronous and `p` points at the Vec below for its whole run.
            unsafe {
                if IsWindowVisible(h).as_bool() {
                    let mut buf = [0u16; 512];
                    let n = GetWindowTextW(h, &mut buf);
                    if n > 0 {
                        let t = String::from_utf16_lossy(&buf[..n as usize]);
                        let mut pid = 0;
                        GetWindowThreadProcessId(h, Some(&mut pid));
                        (*(p.0 as *mut Vec<(String, u32)>)).push((t, pid));
                    }
                }
            }
            true.into()
        }
        let mut out: Vec<(String, u32)> = Vec::new();
        // SAFETY: the callback only pushes into `out`, which outlives the call.
        unsafe {
            let _ = EnumWindows(Some(visit), LPARAM((&raw mut out) as isize));
        }
        // Names are looked up after the enumeration, never inside the callback.
        out.into_iter()
            .map(|(text, pid)| Title {
                text,
                app: (self.0)(pid),
            })
            .collect()
    }
}

/// The provider's key, from the first of its targets that holds a key-shaped value.
fn key(p: &Provider) -> Option<Vec<u8>> {
    key_targets(p.id).iter().find_map(|t| read(t))
}

/// ModePicker saves its key as UTF-8 bytes, FRIDAY as UTF-16: both are read. Anything not
/// key-shaped (it could carry header text) counts as no key.
fn read(target: &str) -> Option<Vec<u8>> {
    let target = HSTRING::from(target);
    let mut record = null_mut();
    // SAFETY: one API-owned record, read within its size, copied, wiped and freed once.
    let mut raw = unsafe {
        CredReadW(&target, CRED_TYPE_GENERIC, None, &mut record).ok()?;
        let r = &*record;
        let raw = (!r.CredentialBlob.is_null() && r.CredentialBlobSize > 0).then(|| {
            let blob =
                std::slice::from_raw_parts_mut(r.CredentialBlob, r.CredentialBlobSize as usize);
            let k = blob.to_vec();
            blob.fill(0);
            k
        });
        CredFree(record.cast());
        raw?
    };
    let utf16 = raw.len() % 2 == 0 && raw.iter().skip(1).step_by(2).all(|&b| b == 0);
    let mut key: Vec<u8> = if utf16 {
        raw.iter().step_by(2).copied().collect()
    } else {
        raw.clone()
    };
    raw.fill(0);
    while key.last().is_some_and(|b| b.is_ascii_whitespace()) {
        key.pop();
    }
    if std::str::from_utf8(&key).is_ok_and(looks_like_key) {
        Some(key)
    } else {
        key.fill(0);
        None
    }
}

struct Handle(*mut core::ffi::c_void);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: owned WinHTTP handle, closed once.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
fn handle(h: *mut core::ffi::c_void) -> Result<Handle, Fail> {
    if h.is_null() {
        Err(Fail::Offline)
    } else {
        Ok(Handle(h))
    }
}

/// One HTTPS POST: no cookies, no redirects, one overall deadline, at most `LIMIT` read on.
/// The only send in the app (ModePicker's Gemini planner uses it too).
pub fn https_post(
    agent: &str,
    host: &str,
    path: &str,
    header: &[u16],
    body: &[u8],
    timeout: Duration,
) -> Result<Vec<u8>, Fail> {
    let begun = Instant::now();
    let t = timeout.as_millis().min(i32::MAX as u128) as i32;
    let off = |_| Fail::Offline;
    let len = u32::try_from(body.len()).map_err(|_| Fail::Offline)?;
    // SAFETY: strings and buffers stay alive through synchronous calls; handles drop in reverse
    // order; reads are bounded by the buffer and LIMIT.
    unsafe {
        let session = handle(WinHttpOpen(
            &HSTRING::from(agent),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, t, t, t, t).map_err(off)?;
        let connection = handle(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let request = handle(WinHttpOpenRequest(
            connection.0,
            w!("POST"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        // No cookies and no redirects: the key never follows a redirect to another host.
        let flags = WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&flags.to_ne_bytes()),
        )
        .map_err(off)?;
        WinHttpSendRequest(
            request.0,
            Some(header),
            Some(body.as_ptr().cast()),
            len,
            len,
            0,
        )
        .map_err(off)?;
        // From here the request is on its way, so a failure still counts against the day.
        let off = |_| Fail::Late;
        WinHttpReceiveResponse(request.0, null_mut()).map_err(off)?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut size,
            null_mut(),
        )
        .map_err(off)?;
        if !(200..300).contains(&status) {
            return Err(Fail::Status(status.min(u16::MAX as u32) as u16));
        }
        let mut out = Vec::new();
        let mut buf = [0u8; 16384];
        // One overall deadline: a server trickling bytes can't hold the caller.
        while out.len() <= LIMIT {
            if begun.elapsed() > timeout {
                return Err(Fail::Late);
            }
            let mut n = 0;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)
                .map_err(off)?;
            if n == 0 {
                break;
            }
            out.extend_from_slice(&buf[..n as usize]);
        }
        Ok(out)
    }
}
