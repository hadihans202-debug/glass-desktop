//! Google Calendar with the sign-in Glass V1 saved (GoogleCalendar.cs): its secret and refresh
//! token are read from Windows Credential Manager where V1 put them, its client id (not a
//! secret) from the settings. Nothing is written back: V1 stays the owner of the sign-in.
//! No token, title, address or answer goes into a log, an error or a file.
use crate::{agenda::Event, gcal_quick as quick};
use serde_json::{Value, json};
use std::{
    ffi::c_void,
    hash::{DefaultHasher, Hash, Hasher},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows::{
    Win32::{Networking::WinHttp::*, Security::Credentials::*},
    core::{HSTRING, PCWSTR, w},
};

const SECOND: i64 = 10_000_000;
const HOUR: i64 = 3600 * SECOND;
/// 1601 to 1970, in days.
const EPOCH: i64 = 134_774;
const TOKENS: &str = "oauth2.googleapis.com";
const CALENDAR: &str = "www.googleapis.com";
const EVENTS: &str = "/calendar/v3/calendars/primary/events";
const FIELDS: &str = "items(iCalUID,status,summary,start(date,dateTime),end(date,dateTime),hangoutLink,location,description,attendees(self,responseStatus))";
const V1_SETTINGS: &str = r"C:\Program Files\G14 Tools\ModePicker\Glass\glass-settings.txt";

/// Why there is nothing new from Google.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trouble {
    /// V1 has saved no sign-in.
    NoSignIn,
    /// Google no longer takes it (a "Testing" app's sign-in ends after about 7 days).
    Expired,
    Refused,
    NoAnswer,
}
impl Trouble {
    pub fn line(self) -> &'static str {
        match self {
            Self::NoSignIn => "Sign in from V1 Glass first",
            Self::Expired => "Google sign-in expired. Sign in again from V1 Glass",
            Self::Refused => "Google refused. Is its Calendar API turned on?",
            Self::NoAnswer => "Can't reach Google. Check the connection",
        }
    }
}

pub(crate) struct SignIn {
    pub id: String,
    pub secret: String,
    pub refresh: String,
}
fn credential(target: PCWSTR) -> Option<String> {
    let mut record = null_mut();
    // SAFETY: one application-owned generic credential. Windows' buffer is cleared and
    // released before returning.
    unsafe {
        CredReadW(target, CRED_TYPE_GENERIC, None, &mut record).ok()?;
        let r = &*record;
        let mut value = None;
        if !r.CredentialBlob.is_null() && r.CredentialBlobSize > 0 {
            let bytes =
                std::slice::from_raw_parts_mut(r.CredentialBlob, r.CredentialBlobSize as usize);
            value = String::from_utf8(bytes.to_vec()).ok();
            bytes.fill(0);
        }
        CredFree(record.cast());
        value.filter(|v| !v.trim().is_empty())
    }
}
fn client_id(settings: &str) -> Option<String> {
    settings
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case("gcal_client_id"))
        .map(|(_, v)| v.trim().to_owned())
        .next_back()
        .filter(|v| !v.is_empty())
}
/// V1's saved sign-in, read where V1 keeps it. Its own settings come first: a new key made
/// there after V2 took its copy counts.
pub(crate) fn saved() -> Option<SignIn> {
    let v1 = std::fs::read_to_string(V1_SETTINGS).unwrap_or_default();
    Some(SignIn {
        id: client_id(&v1).or_else(|| client_id(&crate::settings_text()))?,
        secret: credential(w!("Glass/gcal_client_secret"))?,
        refresh: credential(w!("Glass/gcal_refresh"))?,
    })
}

/// One HTTPS call. `form` and `json` are POST bodies; neither: a GET.
pub(crate) struct Ask {
    pub host: &'static str,
    pub path: String,
    pub bearer: Option<String>,
    pub body: Option<String>,
}
/// The status and the body; None: no answer.
pub(crate) type Answer = Option<(u16, String)>;

struct Handle(*mut c_void);
impl Handle {
    fn new(h: *mut c_void) -> Option<Self> {
        (!h.is_null()).then_some(Self(h))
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
/// Only Google's two hosts, never a redirect, at most ~20 s.
pub(crate) fn send(ask: &Ask) -> Answer {
    if ![TOKENS, CALENDAR].contains(&ask.host) || !ask.path.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let kind = if ask.bearer.is_some() {
        "application/json; charset=utf-8"
    } else {
        "application/x-www-form-urlencoded"
    };
    let mut header = format!("Content-Type: {kind}\r\n");
    if let Some(key) = &ask.bearer {
        if !key.bytes().all(|b| b.is_ascii_graphic()) {
            return None;
        }
        header += &format!("Authorization: Bearer {key}\r\n");
    }
    let header: Vec<u16> = header.encode_utf16().collect();
    let body = ask.body.as_deref().unwrap_or_default();
    let size = u32::try_from(body.len()).ok()?;
    let deadline = Instant::now() + Duration::from_secs(20);
    // SAFETY: strings, header and body stay alive through the synchronous calls. Handles drop
    // in reverse order. Received bytes are bounded by the supplied slice.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("Glass desktop"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 5_000, 5_000, 10_000, 10_000).ok()?;
        let peer = Handle::new(WinHttpConnect(session.0, &HSTRING::from(ask.host), 443, 0))?;
        let request = Handle::new(WinHttpOpenRequest(
            peer.0,
            if ask.body.is_some() {
                w!("POST")
            } else {
                w!("GET")
            },
            &HSTRING::from(&ask.path),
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
        WinHttpSendRequest(
            request.0,
            Some(&header),
            (size > 0).then_some(body.as_ptr().cast()),
            size,
            size,
            0,
        )
        .ok()?;
        WinHttpReceiveResponse(request.0, null_mut()).ok()?;
        let (mut status, mut len) = (0u32, 4);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some((&raw mut status).cast()),
            &mut len,
            null_mut(),
        )
        .ok()?;
        let mut bytes = Vec::new();
        let mut buf = [0u8; 8192];
        while Instant::now() < deadline {
            let mut n = 0;
            WinHttpReadData(request.0, buf.as_mut_ptr().cast(), buf.len() as u32, &mut n).ok()?;
            if n == 0 {
                return Some((status as u16, String::from_utf8(bytes).ok()?));
            }
            if bytes.len() + n as usize > 8 * 1024 * 1024 {
                return None;
            }
            bytes.extend_from_slice(&buf[..n as usize]);
        }
        None
    }
}

fn encode(text: &str) -> String {
    let mut s = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            s.push(char::from(b))
        } else {
            s += &format!("%{b:02X}");
        }
    }
    s
}
fn hashed(value: impl Hash) -> u64 {
    let mut hash = DefaultHasher::new();
    value.hash(&mut hash);
    hash.finish()
}

/// The short-lived token, kept in memory only.
#[derive(Default)]
pub(crate) struct Client {
    /// Whose it is (the refresh token's hash), the token, its end.
    access: Option<(u64, String, Instant)>,
    /// A sign-in Google turned down: not asked again until V1 saves another.
    dead: Option<u64>,
}
impl Client {
    fn token(
        &mut self,
        s: &SignIn,
        web: &mut dyn FnMut(&Ask) -> Answer,
    ) -> Result<String, Trouble> {
        let whose = hashed(&s.refresh);
        if self.dead == Some(whose) {
            return Err(Trouble::Expired);
        }
        if let Some((_, token, _)) =
            (self.access.as_ref()).filter(|a| a.0 == whose && Instant::now() < a.2)
        {
            return Ok(token.clone());
        }
        self.access = None;
        let (status, body) = web(&Ask {
            host: TOKENS,
            path: "/token".into(),
            bearer: None,
            body: Some(format!(
                "client_id={}&client_secret={}&refresh_token={}&grant_type=refresh_token",
                encode(&s.id),
                encode(&s.secret),
                encode(&s.refresh)
            )),
        })
        .ok_or(Trouble::NoAnswer)?;
        let reply: Value = serde_json::from_str(&body).unwrap_or_default();
        if status == 401 || reply["error"] == "invalid_grant" {
            self.dead = Some(whose);
            return Err(Trouble::Expired);
        }
        let token = reply["access_token"]
            .as_str()
            .filter(|t| status == 200 && !t.is_empty())
            .ok_or(Trouble::NoAnswer)?;
        let life = reply["expires_in"].as_u64().unwrap_or(0).min(86_400);
        let end = Instant::now() + Duration::from_secs(life.saturating_sub(60));
        self.access = Some((whose, token.to_owned(), end));
        Ok(token.to_owned())
    }
    fn call(
        &mut self,
        s: &SignIn,
        path: String,
        body: Option<String>,
        web: &mut dyn FnMut(&Ask) -> Answer,
    ) -> Result<Value, Trouble> {
        let mut ask = Ask {
            host: CALENDAR,
            path,
            bearer: None,
            body,
        };
        // A token can end early: one more try with a fresh one.
        for _ in 0..2 {
            ask.bearer = Some(self.token(s, web)?);
            let (status, body) = web(&ask).ok_or(Trouble::NoAnswer)?;
            match status {
                200 => return serde_json::from_str(&body).map_err(|_| Trouble::NoAnswer),
                401 => self.access = None,
                // (Too many calls is a 403 too, and passes.)
                403 if body.contains("ateLimitExceeded") => return Err(Trouble::NoAnswer),
                403 => return Err(Trouble::Refused),
                _ => return Err(Trouble::NoAnswer),
            }
        }
        self.dead = Some(hashed(&s.refresh));
        Err(Trouble::Expired)
    }
    /// The owner's own calendar around now, as wide as the calendar links are read.
    /// shortcut: one page of 2500 events; follow nextPageToken if 110 days ever hold more.
    pub fn events(
        &mut self,
        s: &SignIn,
        now: i64,
        web: &mut dyn FnMut(&Ask) -> Answer,
    ) -> Result<Vec<Event>, Trouble> {
        let path = format!(
            "{EVENTS}?singleEvents=true&orderBy=startTime&maxResults=2500&timeMin={}&timeMax={}&fields={}",
            encode(&stamp(now - 40 * 24 * HOUR)),
            encode(&stamp(now + 70 * 24 * HOUR)),
            encode(FIELDS)
        );
        let reply = self.call(s, path, None, web)?;
        let items = reply["items"].as_array().map_or(&[][..], Vec::as_slice);
        Ok(items
            .iter()
            .filter(|i| !declined(i))
            .filter_map(event)
            .collect())
    }
    /// Put it in the owner's own calendar; what Google made of it.
    pub fn add(
        &mut self,
        s: &SignIn,
        plan: &quick::Plan,
        web: &mut dyn FnMut(&Ask) -> Answer,
    ) -> Result<Option<Event>, Trouble> {
        let body = body(plan).ok_or(Trouble::NoAnswer)?;
        Ok(event(&self.call(s, EVENTS.into(), Some(body), web)?))
    }
}

/// An invitation the owner said No to: Google still lists it.
fn declined(item: &serde_json::Value) -> bool {
    (item["attendees"].as_array().into_iter().flatten())
        .any(|a| a["self"] == true && a["responseStatus"] == "declined")
}
/// UTC ticks as "2026-12-25T10:00:00Z".
fn stamp(at: i64) -> String {
    let seconds = at.div_euclid(SECOND);
    let (y, m, d) = quick::civil(seconds.div_euclid(86_400) - EPOCH);
    let s = seconds.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}
/// "2026-12-25T10:00:00+04:00" (or Z, or with a fraction) as UTC ticks.
fn ticks(s: &str) -> Option<i64> {
    if !s.is_ascii() || s.len() < 20 || !matches!(s.as_bytes()[10], b'T' | b't') {
        return None;
    }
    let two = |s: &str, at: usize, below: i64| {
        let t = s.get(at..at + 2)?;
        (t.bytes().all(|b| b.is_ascii_digit()))
            .then(|| t.parse().ok())
            .flatten()
            .filter(|n: &i64| *n < below)
    };
    let day = quick::parse_date(&s[..10])? + EPOCH;
    let time = two(s, 11, 24)? * 3600 + two(s, 14, 60)? * 60 + two(s, 17, 61)?;
    let zone = &s[s[19..].find(['Z', 'z', '+', '-'])? + 19..];
    let shift = match zone.as_bytes()[0] {
        b'Z' | b'z' => 0,
        sign => {
            let east = two(zone, 1, 24)? * 3600 + two(zone, 4, 60)? * 60;
            if sign == b'-' { -east } else { east }
        }
    };
    Some((day * 86_400 + time - shift) * SECOND)
}
fn body(plan: &quick::Plan) -> Option<String> {
    let when = |at: quick::Minutes| {
        Some(if plan.all_day {
            let (y, m, d) = quick::civil(at.div_euclid(quick::DAY));
            json!({ "date": format!("{y:04}-{m:02}-{d:02}") })
        } else {
            json!({ "dateTime": stamp(quick::to_utc(at)?) })
        })
    };
    Some(
        json!({ "summary": plan.title, "start": when(plan.start)?, "end": when(plan.end)? })
            .to_string(),
    )
}
/// A call link in a text. `agenda::join` checks it again before it opens anything.
fn link(text: &str) -> Option<&str> {
    text.split(|c: char| c.is_whitespace() || "<>\"()'\\".contains(c))
        .map(|w| w.trim_end_matches(['.', ',', ';']))
        .find(|url| {
            let Some((host, path)) = url
                .strip_prefix("https://")
                .and_then(|rest| rest.split_once('/'))
            else {
                return false;
            };
            let starts = match host {
                "meet.google.com" => &[""][..],
                "teams.microsoft.com" => &["l/meetup-join/"],
                "teams.live.com" => &["meet/"],
                h if h == "zoom.us" || h.ends_with(".zoom.us") => &["j/", "my/", "w/"],
                _ => return false,
            };
            (starts.iter()).any(|p| path.strip_prefix(p).is_some_and(|rest| !rest.is_empty()))
        })
}
fn event(v: &Value) -> Option<Event> {
    if v["status"] == "cancelled" {
        return None;
    }
    let at = |v: &Value| match v["date"].as_str() {
        Some(day) => quick::to_utc(quick::parse_date(day)? * quick::DAY),
        None => ticks(v["dateTime"].as_str()?),
    };
    let start = at(&v["start"])?;
    let end = at(&v["end"]).filter(|end| *end > start);
    let title: String = (v["summary"].as_str().unwrap_or_default().trim())
        .chars()
        .take(512)
        .collect();
    let title = if title.is_empty() {
        "Untitled meeting".into()
    } else {
        title
    };
    // The calendar links make the same id from the same event (`agenda::parse`).
    let uid = v["iCalUID"].as_str().unwrap_or(&title);
    Some(Event {
        id: hashed((uid, start)),
        start,
        end: end.unwrap_or(start + HOUR / 4),
        join: ["hangoutLink", "location", "description"]
            .iter()
            .find_map(|k| link(v[k].as_str()?))
            .map(str::to_owned),
        reminder: false,
        title,
    })
}
/// From midnight to midnight here: a day in the calendar, not a meeting to be on time for.
pub fn all_day(e: &Event) -> bool {
    let midnight = |at| crate::widget_data::local_time(at) == "00:00";
    // (23 h: the day the clocks go forward)
    e.end - e.start >= 23 * HOUR && midnight(e.start) && midnight(e.end)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn signed(refresh: &str) -> SignIn {
        SignIn {
            id: "made-up id".into(),
            secret: "made-up&secret".into(),
            refresh: refresh.into(),
        }
    }
    /// An event has no `Debug`: a failed test prints no title.
    fn count(got: Result<Vec<Event>, Trouble>) -> Result<usize, Trouble> {
        got.map(|list| list.len())
    }
    const TOKEN: &str = r#"{"access_token":"short","expires_in":3599}"#;

    #[test]
    fn the_client_id_is_read_as_v1_wrote_it() {
        let text = "\u{feff}a=1\r\ngcal_client_id = old\r\n Gcal_Client_Id=new.apps \r\n";
        assert_eq!(client_id(text).as_deref(), Some("new.apps"));
        assert_eq!(client_id("gcal_client_id=\nx=1"), None);
    }
    #[test]
    fn only_googles_two_hosts_are_ever_asked() {
        for (host, path) in [
            ("example.invalid", "/"),
            (CALENDAR, "/a b"),
            (TOKENS, "/\r\n"),
        ] {
            let ask = Ask {
                host,
                path: path.into(),
                bearer: None,
                body: None,
            };
            assert!(send(&ask).is_none());
        }
    }
    #[test]
    fn times_are_read_and_written_in_utc() {
        let noon = ticks("2026-12-25T12:00:00Z").expect("utc");
        assert_eq!(stamp(noon), "2026-12-25T12:00:00Z");
        assert_eq!(ticks("2026-12-25T16:00:00+04:00"), Some(noon));
        assert_eq!(ticks("2026-12-25T07:00:00.000-05:00"), Some(noon));
        for bad in [
            "2026-12-25",
            "2026-12-25T12:00:00",
            "2026-12-25T25:00:00Z",
            "",
        ] {
            assert_eq!(ticks(bad), None, "{bad}");
        }
    }
    #[test]
    fn events_come_with_their_links_and_whole_days() {
        let mut asked = Vec::new();
        let mut web = |ask: &Ask| -> Answer {
            asked.push((
                ask.host,
                ask.path.clone(),
                ask.bearer.clone(),
                ask.body.clone(),
            ));
            Some((
                200,
                if ask.host == TOKENS {
                    TOKEN.into()
                } else {
                    json!({"items": [
                        {"iCalUID": "a@x", "summary": " Standup ", "status": "confirmed",
                         "start": {"dateTime": "2026-12-25T10:00:00+04:00"},
                         "end": {"dateTime": "2026-12-25T10:30:00+04:00"},
                         "description": "Join: <a href=\"https://us02web.zoom.us/j/123?pwd=x\">"},
                        {"iCalUID": "b@x", "summary": "Holiday",
                         "start": {"date": "2026-12-26"}, "end": {"date": "2026-12-27"},
                         "location": "https://zoom.us.example/j/1"},
                        {"iCalUID": "c@x", "status": "cancelled", "summary": "Gone",
                         "start": {"date": "2026-12-26"}, "end": {"date": "2026-12-27"}},
                        {"iCalUID": "d@x", "start": {"dateTime": "2026-12-28T10:00:00Z"}},
                        {"summary": "No time"},
                        {"iCalUID": "e@x", "summary": "Said no",
                         "start": {"dateTime": "2026-12-28T11:00:00Z"},
                         "attendees": [{"self": true, "responseStatus": "declined"}]}
                    ]})
                    .to_string()
                },
            ))
        };
        let now = ticks("2026-12-25T00:00:00Z").expect("now");
        let mut c = Client::default();
        let s = signed("r&1");
        let got = c.events(&s, now, &mut web).expect("events");
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].title, "Standup");
        assert_eq!(Some(got[0].start), ticks("2026-12-25T06:00:00Z"));
        assert_eq!(got[0].end - got[0].start, HOUR / 2);
        assert_eq!(
            got[0].join.as_deref(),
            Some("https://us02web.zoom.us/j/123?pwd=x")
        );
        assert!(!all_day(&got[0]) && all_day(&got[1]) && got[1].join.is_none());
        assert_eq!(got[2].title, "Untitled meeting");
        assert_eq!(got[0].id, hashed(("a@x", got[0].start)));
        // The next read uses the token it has.
        c.events(&s, now, &mut web).expect("events again");
        assert_eq!(asked.iter().filter(|a| a.0 == TOKENS).count(), 1);
        let form = asked[0].3.as_deref().expect("form");
        assert!(form.contains("client_secret=made-up%26secret&refresh_token=r%261"));
        assert_eq!(asked[1].2.as_deref(), Some("short"));
        assert!(asked[1].1.contains("timeMin=2026-11-15T00%3A00%3A00Z"));
        assert!(asked[1].3.is_none() && !asked[1].1.contains("short"));
    }
    #[test]
    fn a_dead_sign_in_is_not_asked_about_again_until_v1_saves_another() {
        let mut calls = 0;
        let mut c = Client::default();
        let mut no = |_: &Ask| -> Answer {
            calls += 1;
            Some((400, r#"{"error":"invalid_grant"}"#.into()))
        };
        for _ in 0..3 {
            assert_eq!(
                count(c.events(&signed("one"), 0, &mut no)),
                Err(Trouble::Expired)
            );
        }
        assert_eq!(
            count(c.events(&signed("two"), 0, &mut no)),
            Err(Trouble::Expired)
        );
        assert_eq!(calls, 2);
    }
    #[test]
    fn an_early_end_of_the_token_gets_one_more_try() {
        let mut c = Client::default();
        let (mut tokens, mut reads) = (0, 0);
        let mut web = |ask: &Ask| -> Answer {
            if ask.host == TOKENS {
                tokens += 1;
                return Some((200, TOKEN.into()));
            }
            reads += 1;
            Some(if reads == 1 {
                (401, String::new())
            } else {
                (200, "{}".into())
            })
        };
        assert_eq!(count(c.events(&signed("r"), 0, &mut web)), Ok(0));
        assert_eq!((tokens, reads), (2, 2));
        for (answer, want) in [
            (Some((403, "{}")), Trouble::Refused),
            (Some((403, "rateLimitExceeded")), Trouble::NoAnswer),
            (Some((500, "")), Trouble::NoAnswer),
            (None, Trouble::NoAnswer),
            (Some((401, "")), Trouble::Expired),
        ] {
            let mut web = |ask: &Ask| -> Answer {
                if ask.host == TOKENS {
                    return Some((200, TOKEN.into()));
                }
                answer.map(|(s, b)| (s, b.to_owned()))
            };
            assert_eq!(count(c.events(&signed("r"), 0, &mut web)), Err(want));
        }
    }
    #[test]
    fn an_added_event_is_sent_once_as_google_wants_it() {
        let day = quick::days(2026, 12, 31) * quick::DAY;
        let timed = quick::Plan {
            title: "Tea \"&\" talk".into(),
            start: day + 570,
            end: day + 600,
            all_day: false,
        };
        let mut sent = Vec::new();
        let mut web = |ask: &Ask| -> Answer {
            if ask.host == TOKENS {
                return Some((200, TOKEN.into()));
            }
            sent.push((ask.path.clone(), ask.body.clone().expect("a body")));
            Some((200, ask.body.clone().expect("a body")))
        };
        let mut c = Client::default();
        let made = c.add(&signed("r"), &timed, &mut web).expect("added");
        assert_eq!(made.expect("event").title, "Tea \"&\" talk");
        let whole = quick::Plan {
            title: "Trip".into(),
            start: day,
            end: day + quick::DAY,
            all_day: true,
        };
        c.add(&signed("r"), &whole, &mut web).expect("added");
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0].0, EVENTS);
        let v: Value = serde_json::from_str(&sent[0].1).expect("json");
        assert_eq!(
            ticks(v["start"]["dateTime"].as_str().expect("start")),
            quick::to_utc(day + 570)
        );
        let v: Value = serde_json::from_str(&sent[1].1).expect("json");
        assert_eq!(v["start"], json!({"date": "2026-12-31"}));
        // Google's end is the day after.
        assert_eq!(v["end"], json!({"date": "2027-01-01"}));
    }
}
