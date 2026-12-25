//! User-initiated PKCE login. Run on the player worker, never in the frame loop.
//! No service response, credential, track, callback or URL goes into diagnostics.
use serde_json::Value;
use std::{
    ffi::c_void,
    io::{Read, Write},
    net::TcpListener,
    ptr::{null, null_mut},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::ERROR_NOT_FOUND,
        Networking::WinHttp::*,
        Security::{Credentials::*, Cryptography::*},
    },
    core::{HSTRING, PCWSTR, PSTR, PWSTR, w},
};

type Reply<T> = Result<T, &'static str>;
pub const CLIENT_TARGET: &str = "GlassV2/SpotifyClientId";
const REFRESH: &str = "GlassV2/SpotifyRefresh";
const REDIRECT: &str = "http://127.0.0.1:43821/callback";
const SCOPE: &str = "user-read-playback-state user-read-currently-playing user-modify-playback-state user-read-recently-played user-top-read playlist-modify-private user-library-modify user-library-read";
const LOGIN: &str = "Connect Spotify first";
const NETWORK: &str = "Spotify unavailable";
const STORE: &str = "Credential Manager unavailable";
const BAD: &str = "Spotify sign-in failed";
struct Session {
    bearer: String,
    expires: Instant,
    refresh: String,
}
// A disconnect while the login browser is still open cancels the pending callback.
static LOGIN_EPOCH: AtomicU64 = AtomicU64::new(0);
static ACCESS: Mutex<Option<Session>> = Mutex::new(None);

fn read(name: &str) -> Reply<Option<String>> {
    let mut p = null_mut();
    // SAFETY: owned terminated target, successful CredReadW owns a record until CredFree.
    unsafe {
        if let Err(e) = CredReadW(&HSTRING::from(name), CRED_TYPE_GENERIC, None, &mut p) {
            return if e.code() == ERROR_NOT_FOUND.to_hresult() {
                Ok(None)
            } else {
                Err(STORE)
            };
        }
        let r = &*p;
        let value = if r.CredentialBlob.is_null() || r.CredentialBlobSize == 0 {
            None
        } else {
            let b = std::slice::from_raw_parts_mut(r.CredentialBlob, r.CredentialBlobSize as usize);
            let s = String::from_utf8(b.to_vec()).ok();
            b.fill(0);
            s
        };
        CredFree(p.cast());
        Ok(value)
    }
}
fn write(name: &str, value: &str) -> Reply<()> {
    let name = HSTRING::from(name);
    if value.is_empty() {
        // SAFETY: fixed target within this app, valid for this synchronous call.
        return match unsafe { CredDeleteW(&name, CRED_TYPE_GENERIC, None) } {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
            _ => Err(STORE),
        };
    }
    if value.len() > 2560 {
        return Err(STORE);
    }
    let mut bytes = value.as_bytes().to_vec();
    let record = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(name.as_ptr().cast_mut()),
        UserName: PWSTR(w!("GlassV2").0.cast_mut()),
        CredentialBlobSize: bytes.len() as u32,
        CredentialBlob: bytes.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: pointers stay valid throughout the synchronous copy.
    let result = unsafe { CredWriteW(&record, 0) }.map_err(|_| STORE);
    bytes.fill(0);
    result
}
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
pub fn configured() -> bool {
    read(CLIENT_TARGET)
        .ok()
        .flatten()
        .is_some_and(|id| valid_id(&id))
}
pub fn connected() -> bool {
    read(REFRESH).ok().flatten().is_some()
}
// Settings and the shell are separate processes. Serialize only short
// credential changes, never the browser wait or a network round trip.
fn credential_change(f: impl FnOnce() -> Reply<()>) -> Reply<()> {
    use windows::Win32::{
        Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0},
        System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    };
    // SAFETY: terminated constant, handle closed on both paths. Only the thread
    // that acquired the mutex releases it.
    unsafe {
        let lock =
            CreateMutexW(None, false, w!(r"Local\GlassV2.Spotify.Auth")).map_err(|_| STORE)?;
        if !matches!(WaitForSingleObject(lock, 0), WAIT_OBJECT_0 | WAIT_ABANDONED) {
            let _ = CloseHandle(lock);
            return Err(STORE);
        }
        let result = f();
        let _ = ReleaseMutex(lock);
        let _ = CloseHandle(lock);
        result
    }
}
pub fn disconnect() -> Reply<()> {
    let mut cache = ACCESS.lock().map_err(|_| STORE)?;
    LOGIN_EPOCH.fetch_add(1, Ordering::AcqRel);
    *cache = None;
    credential_change(|| write(REFRESH, ""))
}
pub fn set_client_id(value: &str) -> Reply<()> {
    let id = value.trim();
    if !id.is_empty() && !valid_id(id) {
        return Err("Expected a 32-character Spotify client ID");
    }
    credential_change(|| {
        if id.is_empty() || read(CLIENT_TARGET)?.as_deref() != Some(id) {
            LOGIN_EPOCH.fetch_add(1, Ordering::AcqRel);
            write(REFRESH, "")?;
            write(CLIENT_TARGET, id)?;
        }
        Ok(())
    })
}

fn encode(text: &str) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            s.push(char::from(b))
        } else {
            let _ = write!(s, "%{b:02X}");
        }
    }
    s
}
fn b64(bytes: &[u8; 32]) -> Reply<String> {
    let mut out = [0u8; 45];
    let mut len = out.len() as u32;
    // SAFETY: 32 bytes encode to 44 characters and a terminator without line breaks.
    unsafe {
        CryptBinaryToStringA(
            bytes,
            CRYPT_STRING(CRYPT_STRING_BASE64.0 | CRYPT_STRING_NOCRLF),
            Some(PSTR(out.as_mut_ptr())),
            &mut len,
        )
    }
    .ok()
    .map_err(|_| BAD)?;
    Ok(std::str::from_utf8(&out[..43])
        .map_err(|_| BAD)?
        .replace('+', "-")
        .replace('/', "_"))
}
fn random() -> Reply<String> {
    let mut bytes = [0; 32];
    // SAFETY: Windows system RNG fills the entire fixed-size buffer.
    unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }
        .ok()
        .map_err(|_| BAD)?;
    b64(&bytes)
}
fn challenge(verifier: &str) -> Reply<String> {
    let mut hash = [0; 32];
    // SAFETY: SHA256 pseudo-handle and correctly sized digest, no retained pointers.
    unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            None,
            verifier.as_bytes(),
            &mut hash,
        )
    }
    .ok()
    .map_err(|_| BAD)?;
    b64(&hash)
}
fn callback<'a>(line: &'a str, state: &str) -> Option<Reply<&'a str>> {
    let query = line.strip_prefix("GET /callback?")?.split_once(' ')?.0;
    let mut code = None;
    let mut matched = false;
    for kv in query.split('&') {
        let (k, v) = kv.split_once('=')?;
        match k {
            "state" if matched || v != state => return None,
            "state" => matched = true,
            "error" => {
                return query
                    .split('&')
                    .any(|pair| pair.strip_prefix("state=") == Some(state))
                    .then_some(Err("Spotify sign-in cancelled"));
            }
            "code"
                if code.is_none()
                    && !v.is_empty()
                    && v.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._~%=".contains(&b)) =>
            {
                code = Some(v)
            }
            "code" => return None,
            _ => {}
        }
    }
    matched.then_some(code.ok_or(BAD))
}
fn authorize(id: &str, verifier: &str) -> Reply<String> {
    let state = random()?;
    let server =
        TcpListener::bind(("127.0.0.1", 43821)).map_err(|_| "Spotify sign-in port busy")?;
    server.set_nonblocking(true).map_err(|_| BAD)?;
    if crate::desktop::game_holds_screen()
        || !crate::search::open_url(&format!(
            "https://accounts.spotify.com/authorize?response_type=code&client_id={id}&redirect_uri={}&scope={}&state={state}&code_challenge_method=S256&code_challenge={}",
            encode(REDIRECT),
            encode(SCOPE),
            challenge(verifier)?
        ))
    {
        return Err(BAD);
    }
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        let (mut stream, _) = match server.accept() {
            Ok(s) => s,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(60));
                continue;
            }
            Err(_) => return Err(BAD),
        };
        let timeout = Some(Duration::from_secs(2));
        stream.set_nonblocking(false).map_err(|_| BAD)?;
        stream.set_read_timeout(timeout).map_err(|_| BAD)?;
        stream.set_write_timeout(timeout).map_err(|_| BAD)?;
        let mut buf = [0u8; 8192];
        let mut pos = 0;
        while pos < buf.len() && Instant::now() < deadline {
            let Ok(n) = stream.read(&mut buf[pos..]) else {
                break;
            };
            pos += n;
            if n == 0 || buf[..pos].windows(4).any(|b| b == b"\r\n\r\n") {
                break;
            }
        }
        let Some(code) = std::str::from_utf8(&buf[..pos])
            .ok()
            .and_then(|s| s.lines().next())
            .and_then(|line| callback(line, &state))
        else {
            continue;
        };
        let _=stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nConnection: close\r\n\r\nReturn to Glass to check your Spotify connection.");
        return code.map(str::to_owned);
    }
    Err("Spotify sign-in timed out")
}

struct Handle(*mut c_void);
impl Handle {
    fn new(p: *mut c_void) -> Reply<Self> {
        if p.is_null() {
            Err(NETWORK)
        } else {
            Ok(Self(p))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: unique owner of a valid synchronous WinHTTP handle.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
fn https(method: &str, path: &str, bearer: Option<&str>, body: &str) -> Reply<Value> {
    let (host, header) = match bearer {
        Some(key) if !key.is_empty() && key.bytes().all(|b| b.is_ascii_graphic()) => (
            "api.spotify.com",
            format!("Authorization: Bearer {key}\r\nContent-Type: application/json\r\n"),
        ),
        Some(_) => return Err(LOGIN),
        None => (
            "accounts.spotify.com",
            "Content-Type: application/x-www-form-urlencoded\r\n".into(),
        ),
    };
    let header: Vec<_> = header.encode_utf16().collect();
    let size = u32::try_from(body.len()).map_err(|_| NETWORK)?;
    let err = |_| NETWORK;
    // SAFETY: synchronous handles live in reverse drop order. All buffers retain
    // storage for their whole use; request data lives through ReceiveResponse.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("GlassV2"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 7000, 7000).map_err(err)?;
        let peer = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), 443, 0))?;
        let req = Handle::new(WinHttpOpenRequest(
            peer.0,
            &HSTRING::from(method),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let flags = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES;
        WinHttpSetOption(
            Some(req.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&flags.to_ne_bytes()),
        )
        .map_err(err)?;
        WinHttpSendRequest(
            req.0,
            Some(&header),
            (size > 0).then_some(body.as_ptr().cast()),
            size,
            size,
            0,
        )
        .map_err(err)?;
        WinHttpReceiveResponse(req.0, null_mut()).map_err(err)?;
        let mut status = 0u32;
        let mut len = 4;
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut len,
            null_mut(),
        )
        .map_err(err)?;
        match status {
            204 => return Ok(Value::Null),
            200..=299 => {}
            400 | 401 if bearer.is_none() => return Err(LOGIN),
            401 => return Err(LOGIN),
            403 => return Err("Spotify permission or Premium required"),
            404 => return Err("Spotify device or item unavailable"),
            429 => return Err("Spotify is busy. Try later"),
            _ => return Err(NETWORK),
        }
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut bytes = Vec::new();
        let mut buf = [0u8; 8192];
        while Instant::now() < deadline {
            let mut n = 0;
            WinHttpReadData(req.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)
                .map_err(err)?;
            if n == 0 {
                return if bytes.is_empty() {
                    Ok(Value::Null)
                } else {
                    reply_body(method, &bytes)
                };
            }
            if bytes.len() + n as usize > 4 * 1024 * 1024 {
                return Err(NETWORK);
            }
            bytes.extend_from_slice(&buf[..n as usize]);
        }
    }
    Err(NETWORK)
}
/// A 2xx reply's body. Player commands may answer with plain text: only a read needs JSON.
fn reply_body(method: &str, bytes: &[u8]) -> Reply<Value> {
    serde_json::from_slice(bytes).or_else(|_| {
        if method == "GET" {
            Err(NETWORK)
        } else {
            Ok(Value::Null)
        }
    })
}
#[test]
fn only_a_read_needs_a_json_body() {
    assert_eq!(reply_body("POST", b"abc123"), Ok(Value::Null));
    assert_eq!(reply_body("PUT", b"abc123"), Ok(Value::Null));
    assert_eq!(reply_body("GET", b"abc123"), Err(NETWORK));
    assert_eq!(reply_body("GET", b"{}"), Ok(serde_json::json!({})));
}
fn token(form: &str, id: &str, prior: Option<&str>) -> Reply<Session> {
    let response = https("POST", "/api/token", None, form)?;
    let access = response["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or(BAD)?;
    let refresh = response["refresh_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or(prior)
        .ok_or(BAD)?;
    credential_change(|| {
        if client()? != id || (prior.is_some() && read(REFRESH)?.as_deref() != prior) {
            return Err(LOGIN);
        }
        if Some(refresh) != prior {
            write(REFRESH, refresh)?;
        }
        Ok(())
    })?;
    let secs = response["expires_in"]
        .as_u64()
        .unwrap_or(3600)
        .min(3600)
        .saturating_sub(45);
    Ok(Session {
        bearer: access.to_owned(),
        expires: Instant::now() + Duration::from_secs(secs),
        refresh: refresh.to_owned(),
    })
}
fn client() -> Reply<String> {
    read(CLIENT_TARGET)?
        .filter(|id| valid_id(id))
        .ok_or("Add Spotify client ID in Settings")
}
pub fn connect() -> Reply<()> {
    let epoch = LOGIN_EPOCH.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
    let id = client()?;
    let verifier = random()?;
    let code = authorize(&id, &verifier)?;
    let mut cache = ACCESS.lock().map_err(|_| STORE)?;
    if LOGIN_EPOCH.load(Ordering::Acquire) != epoch || client()? != id {
        return Err(LOGIN);
    }
    *cache = Some(token(
        &format!(
            "grant_type=authorization_code&code={code}&redirect_uri={}&client_id={id}&code_verifier={verifier}",
            encode(REDIRECT)
        ),
        &id,
        None,
    )?);
    Ok(())
}
pub(super) fn request(method: &str, path: &str, body: Option<&Value>) -> Reply<Value> {
    if !matches!(method, "GET" | "POST" | "PUT" | "DELETE")
        || !path.starts_with('/')
        || path.starts_with("//")
        || path.len() > 8192
        || path.contains(['\\', '#'])
        || !path.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err("Invalid Spotify request");
    }
    let mut cache = ACCESS.lock().map_err(|_| STORE)?;
    let Some(refresh) = read(REFRESH)? else {
        *cache = None;
        return Err(LOGIN);
    };
    if cache
        .as_ref()
        .is_none_or(|s| Instant::now() >= s.expires || s.refresh != refresh)
    {
        let id = client()?;
        *cache = Some(token(
            &format!(
                "grant_type=refresh_token&client_id={}&refresh_token={}",
                id,
                encode(&refresh)
            ),
            &id,
            Some(&refresh),
        )?);
    }
    let access = &cache.as_ref().ok_or(LOGIN)?.bearer;
    let data = body.map(Value::to_string).unwrap_or_default();
    let result = https(method, &format!("/v1{path}"), Some(access), &data);
    if matches!(result, Err(LOGIN)) {
        *cache = None
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spotify_pkce_rfc7636_vector() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk").as_deref(),
            Ok("E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM")
        );
        assert_eq!(encode("a+b/= &"), "a%2Bb%2F%3D%20%26");
    }
    #[test]
    fn spotify_loopback_requires_state_and_one_code() {
        for invalid in [
            "GET /callback?code=x HTTP/1.1",
            "GET /callback?state=other&code=x HTTP/1.1",
            "GET /callback?state=s&code=x&code=y HTTP/1.1",
            "GET /other?state=s&code=x HTTP/1.1",
        ] {
            assert_eq!(callback(invalid, "s"), None);
        }
        assert_eq!(
            callback("GET /callback?code=x&state=s HTTP/1.1", "s"),
            Some(Ok("x"))
        );
        assert!(matches!(
            callback("GET /callback?error=access_denied&state=s HTTP/1.1", "s"),
            Some(Err(_))
        ));
    }
}
