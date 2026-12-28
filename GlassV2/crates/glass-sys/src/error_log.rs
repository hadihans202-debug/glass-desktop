//! What an error line says: which call failed (a short fixed label, never personal data), and the
//! same line no more than once a minute.
use std::{
    collections::HashMap,
    error::Error,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// An error that knows which call failed. Reads as its source.
#[derive(Debug)]
pub struct Failed {
    pub call: &'static str,
    pub source: windows::core::Error,
}
impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.source.fmt(f)
    }
}
impl Error for Failed {}
/// `result.call("dock.snapshot")?`
pub trait Call<T> {
    fn call(self, label: &'static str) -> Result<T, Failed>;
}
impl<T> Call<T> for windows::core::Result<T> {
    fn call(self, label: &'static str) -> Result<T, Failed> {
        self.map_err(|source| Failed {
            call: label,
            source,
        })
    }
}
/// The local date and time a log line starts with. Written by the writers, never part of `line`,
/// which is also the once-a-minute key.
pub fn stamp() -> String {
    stamped(&crate::preview::time())
}
fn stamped(t: &windows::Win32::Foundation::SYSTEMTIME) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}
#[test]
fn a_stamp_has_the_date_and_the_time() {
    let t = windows::Win32::Foundation::SYSTEMTIME {
        wYear: 2026,
        wMonth: 12,
        wDay: 28,
        wHour: 8,
        wMinute: 5,
        wSecond: 3,
        ..Default::default()
    };
    assert_eq!(stamped(&t), "2026-12-28 08:05:03");
}
const REPEAT: Duration = Duration::from_secs(60);
/// The line to write, or None: the same one was written under a minute ago. `op` is a fixed
/// option name and `reason` a fixed phrase, used when there is no HRESULT.
pub fn line(op: &str, e: &(dyn Error + 'static), reason: &str) -> Option<String> {
    static SEEN: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Default::default);
    let line = text(op, e, reason);
    let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    fresh(&mut seen, &line, Instant::now()).then_some(line)
}
fn text(op: &str, e: &(dyn Error + 'static), reason: &str) -> String {
    let call = e
        .downcast_ref::<Failed>()
        .map_or(String::new(), |f| format!(" {}", f.call));
    match crate::search::hresult(e) {
        Some(code) => format!("ERROR {op}{call} HRESULT 0x{code:08X}"),
        None => format!("ERROR {op}{call} {reason}"),
    }
}
/// Lines are built from fixed labels and codes, so the map stays small.
fn fresh(seen: &mut HashMap<String, Instant>, line: &str, now: Instant) -> bool {
    if seen
        .get(line)
        .is_some_and(|at| now.duration_since(*at) < REPEAT)
    {
        return false;
    }
    seen.insert(line.into(), now);
    true
}

#[test]
fn an_error_line_names_the_call_and_the_code() {
    let e = Err::<(), _>(windows::core::Error::from_hresult(
        windows::Win32::Foundation::E_INVALIDARG,
    ))
    .call("dock.snapshot")
    .expect_err("error");
    assert_eq!(
        text("--shell-dock", &e, "unused"),
        "ERROR --shell-dock dock.snapshot HRESULT 0x80070057"
    );
    assert_eq!(crate::search::hresult(&e), Some(0x8007_0057_u32 as i32));
    let other = std::io::Error::other("private diagnostic");
    assert_eq!(
        text("run", &other, "system or output failure"),
        "ERROR run system or output failure"
    );
}
#[test]
fn the_same_line_is_written_once_a_minute() {
    let (mut seen, now) = (HashMap::new(), Instant::now());
    assert!(fresh(&mut seen, "a", now));
    assert!(!fresh(&mut seen, "a", now + REPEAT / 2));
    assert!(fresh(&mut seen, "b", now + REPEAT / 2));
    assert!(fresh(&mut seen, "a", now + REPEAT));
}
