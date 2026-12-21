//! Owner-selected HTTPS lyrics endpoint (`fetch`) and the fixed built-in lyric sites (`get`). No credentials or cookies; the owner endpoint follows no redirects.
pub mod script;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows::{
    Data::Json::{JsonArray, JsonObject},
    Win32::Networking::WinHttp::*,
    core::{HSTRING, PCWSTR, w},
};
struct Handle(*mut c_void);
impl Handle {
    fn new(h: *mut c_void) -> Option<Self> {
        if h.is_null() { None } else { Some(Self(h)) }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: exactly one owner per successful synchronous WinHTTP allocation.
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}
fn escape(value: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
fn endpoint(
    template: &str,
    title: &str,
    artist: &str,
    seconds: u64,
) -> Option<(String, u16, String)> {
    if template.len() > 2048
        || title.len() > 1024
        || artist.len() > 1024
        || template.contains(['#', '\\'])
        || !template.bytes().all(|b| b.is_ascii_graphic())
    {
        return None;
    }
    let (base, query) = template.strip_prefix("https://")?.split_once('?')?;
    if base.contains(['{', '}', '@']) || !query.contains("{title}") {
        return None;
    }
    let (host, path) = base.split_once('/').unwrap_or((base, ""));
    let (host, port) = match host.split_once(':') {
        Some((name, port)) => (name, port.parse::<u16>().ok()?),
        None => (host, 443),
    };
    if port == 0
        || host.is_empty()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
    {
        return None;
    }
    let query = query
        .replace("{title}", &escape(title))
        .replace("{artist}", &escape(artist))
        .replace("{duration}", &seconds.to_string());
    if query.contains(['{', '}']) {
        return None;
    }
    Some((host.into(), port, format!("/{path}?{query}")))
}
fn response(body: &str) -> Option<String> {
    let body = body.trim_start_matches('\u{feff}').trim();
    if body.len() > 1_048_576 || body.is_empty() || body.starts_with('<') {
        return None;
    }
    let json = if body.starts_with('{') {
        JsonObject::Parse(&HSTRING::from(body)).ok()?
    } else if body
        .strip_prefix('[')
        .is_some_and(|v| v.trim_start().starts_with('{'))
    {
        JsonArray::Parse(&HSTRING::from(body))
            .ok()?
            .GetObjectAt(0)
            .ok()?
    } else {
        return Some(body.to_owned());
    };
    ["syncedLyrics", "plainLyrics", "lyrics"]
        .into_iter()
        .filter_map(|k| json.GetNamedString(&HSTRING::from(k)).ok())
        .map(|s| s.to_string_lossy())
        .find(|s| !s.trim().is_empty() && !s.trim_start().starts_with('<'))
}
/// The caller supplies an explicitly opted-in template, on a worker only.
pub fn fetch(template: &str, title: &str, artist: &str, seconds: u64) -> Option<String> {
    let (host, port, path) = endpoint(template, title, artist, seconds)?;
    let _com = crate::status::Worker::new().ok()?;
    let reply = request(&host, port, &path, false, 1_048_576)?;
    if reply.status != 200 {
        return None;
    }
    response(std::str::from_utf8(&reply.body).ok()?)
}
struct Reply {
    status: u32,
    body: Vec<u8>,
    location: Option<String>,
}
/// One GET. Never follows redirects, sends no cookies or credentials. `builtin` = the fixed lyric sites: system proxy
/// and 4 s timeouts; the owner's endpoint keeps NO_PROXY and 1 s timeouts. Overall limit 4 s.
fn request(host: &str, port: u16, path: &str, builtin: bool, cap: usize) -> Option<Reply> {
    let deadline = Instant::now() + Duration::from_secs(4);
    let (access, ms) = if builtin {
        (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, 4000)
    } else {
        (WINHTTP_ACCESS_TYPE_NO_PROXY, 1000)
    };
    // SAFETY: strings stay alive through synchronous calls. Handles drop in reverse order.
    // Received bytes are bounded by the supplied slice, and no borrowed output escapes.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("GlassV2 Lyrics"),
            access,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, ms, ms, ms, ms).ok()?;
        let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            &HSTRING::from(path),
            PCWSTR::null(),
            PCWSTR::null(),
            null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let flags =
            WINHTTP_DISABLE_AUTHENTICATION | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS;
        WinHttpSetOption(
            Some(request.0),
            WINHTTP_OPTION_DISABLE_FEATURE,
            Some(&flags.to_ne_bytes()),
        )
        .ok()?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, null_mut()).ok()?;
        let mut status = 0u32;
        let mut len = 4;
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut len,
            null_mut(),
        )
        .ok()?;
        let mut location = None;
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let mut buf = [0u16; 1024];
            let mut n = 2048u32;
            if WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_LOCATION,
                PCWSTR::null(),
                Some(buf.as_mut_ptr().cast()),
                &mut n,
                null_mut(),
            )
            .is_ok()
            {
                location = Some(String::from_utf16_lossy(&buf[..(n / 2) as usize]));
            }
        }
        let mut body = Vec::new();
        if status == 200 {
            let mut buf = [0u8; 8192];
            loop {
                if Instant::now() >= deadline {
                    return None;
                }
                let mut n = 0;
                WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n)
                    .ok()?;
                if n == 0 {
                    break;
                }
                if body.len() + n as usize > cap {
                    return None;
                }
                body.extend_from_slice(&buf[..n as usize]);
            }
        }
        Some(Reply {
            status,
            body,
            location,
        })
    }
}

/// The only sites the built-in sources may ask.
const HOSTS: [&str; 6] = [
    "lrclib.net",
    "music.163.com",
    "www.megalobiz.com",
    "megalobiz.com",
    "api.lrcmux.dev",
    "genius.com",
];
/// A path (query included) as sent: no controls, spaces or fragments; non-ASCII bytes percent-encoded.
fn clean_path(path: &str) -> Option<String> {
    use std::fmt::Write;
    if path.bytes().any(|b| b <= b' ' || b == 0x7f || b == b'#') {
        return None;
    }
    let mut out = String::new();
    for b in path.bytes() {
        if b.is_ascii() {
            out.push(char::from(b));
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    Some(out)
}
fn builtin_target(url: &str) -> Option<(&str, String)> {
    let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
    HOSTS
        .contains(&host)
        .then(|| clean_path(&format!("/{path}")).map(|p| (host, p)))?
}
/// A redirect may only stay on the same site: the same host, or its www / apex twin (Megalobiz sends www to the apex).
fn redirect_target(location: &str, host: &str) -> Option<(&'static str, String)> {
    let www = |h: &str| h.strip_prefix("www.").unwrap_or(h).to_owned();
    let (target, path) = match location.strip_prefix("https://") {
        Some(rest) => rest.split_once('/')?,
        None if location.starts_with('/') && !location.starts_with("//") => (host, &location[1..]),
        None => return None,
    };
    let target = HOSTS
        .into_iter()
        .find(|h| *h == target && www(h) == www(host))?;
    clean_path(&format!("/{path}")).map(|p| (target, p))
}
/// GET for the built-in lyric sources (fixed https hosts only, at most 4 MB, 4 s). `Ok(None)` = HTTP 404.
/// Redirects are followed by hand, same host only. Worker thread only. Nothing is logged.
#[allow(clippy::result_unit_err)]
pub fn get(url: &str) -> Result<Option<String>, ()> {
    let (mut host, mut path) = builtin_target(url).ok_or(())?;
    for _ in 0..4 {
        let reply = request(host, 443, &path, true, 4 << 20).ok_or(())?;
        match reply.status {
            200 => return String::from_utf8(reply.body).map(Some).map_err(drop),
            404 => return Ok(None),
            301 | 302 | 303 | 307 | 308 => {
                (host, path) = redirect_target(&reply.location.ok_or(())?, host).ok_or(())?
            }
            _ => return Err(()),
        }
    }
    Err(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_query_metadata() {
        let url = "https://example.invalid:8443/lyrics?t={title}&a={artist}&d={duration}";
        assert_eq!(
            endpoint(url, "a &/b", "C#雪", 80),
            Some((
                "example.invalid".into(),
                8443,
                "/lyrics?t=a%20%26%2Fb&a=C%23%E9%9B%AA&d=80".into()
            ))
        );
        for bad in [
            "http://x/?q={title}",
            "https://{artist}/?q={title}",
            "https://x/?q={title}&a={album}",
            "https://x/?q={title}&k={key}",
            "https://x/{title}?a={artist}",
        ] {
            assert!(endpoint(bad, "", "", 0).is_none());
        }
    }
    #[test]
    fn builtin_hosts_only() {
        assert_eq!(builtin_target("https://genius.com/a b").map(|t| t.0), None);
        assert_eq!(
            builtin_target("https://genius.com/x-\u{e9}?q=1"),
            Some(("genius.com", "/x-%C3%A9?q=1".into()))
        );
        for bad in [
            "http://lrclib.net/api",
            "https://evil.example/api",
            "https://lrclib.net.evil.example/api",
            "https://user@lrclib.net/api",
            "https://lrclib.net",
            "https://lrclib.net/a#b",
        ] {
            assert!(builtin_target(bad).is_none(), "{bad}");
        }
        assert_eq!(
            redirect_target("/b?c=1", "genius.com"),
            Some(("genius.com", "/b?c=1".into()))
        );
        assert_eq!(
            redirect_target("https://megalobiz.com/s?q=a+b", "www.megalobiz.com"),
            Some(("megalobiz.com", "/s?q=a+b".into()))
        );
        for (bad, host) in [
            ("//evil/b", "genius.com"),
            ("https://evil.example/b", "genius.com"),
            ("http://genius.com/b", "genius.com"),
            ("https://genius.com.evil/b", "genius.com"),
            ("https://lrclib.net/b", "genius.com"),
        ] {
            assert!(redirect_target(bad, host).is_none(), "{bad}");
        }
    }
    #[test]
    fn synthetic_responses() {
        let _com = crate::status::Worker::new().expect("worker");
        assert_eq!(
            response(r#"[{"syncedLyrics":"[00:01]A","plainLyrics":"B"}]"#).as_deref(),
            Some("[00:01]A")
        );
        assert_eq!(
            response(r#"{"lyrics":"Example"}"#).as_deref(),
            Some("Example")
        );
        assert!(response(" <html>").is_none());
        assert!(response("{").is_none());
    }
}
