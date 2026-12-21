//! A ShareX screen recording in progress (V1 ShareX.Recording): ShareX records with ffmpeg,
//! so while ShareX's ffmpeg runs a recording is on. A ShareX window showing (the copies hook)
//! arms a 2 s check of the process list, kept while ffmpeg runs, else stopped after 90 s.
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::*,
    System::{Diagnostics::ToolHelp::*, Threading::*},
};

const POLL: Duration = Duration::from_secs(2);
const ARMED: Duration = Duration::from_secs(90);

/// V1 `ShareX.Next`: (recording now, keep polling).
pub(super) fn next(was: bool, ffmpeg: bool, since_armed: Duration) -> (bool, bool) {
    (ffmpeg, ffmpeg || (!was && since_armed < ARMED))
}

#[derive(Default)]
pub(super) struct Recording {
    armed: Option<Instant>,
    next: Option<Instant>,
    /// When ShareX's ffmpeg started (on this clock).
    since: Option<Instant>,
}
impl Recording {
    pub(super) fn due(&self) -> Option<Instant> {
        self.next
    }
    pub(super) fn arm(&mut self, now: Instant) {
        self.armed = Some(now);
        self.next.get_or_insert(now);
    }
    pub(super) fn read(&mut self, now: Instant) -> Option<Instant> {
        let started = ffmpeg_started();
        let armed = self
            .armed
            .map_or(ARMED, |a| now.saturating_duration_since(a));
        let (on, keep) = next(self.since.is_some(), started.is_some(), armed);
        self.next = keep.then(|| now + POLL);
        self.since = if on {
            self.since
                .or_else(|| Some(started.map_or(now, |ago| now.checked_sub(ago).unwrap_or(now))))
        } else {
            None
        };
        self.since
    }
}

/// How long ago the oldest ffmpeg from a ShareX folder started; None if none runs.
fn ffmpeg_started() -> Option<Duration> {
    let mut oldest: Option<Duration> = None;
    // SAFETY: a process snapshot walked with a sized entry; each process opened for a limited
    // query only and closed.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut e = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let n = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(260);
            if String::from_utf16_lossy(&e.szExeFile[..n]).eq_ignore_ascii_case("ffmpeg.exe")
                && let Ok(p) =
                    OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID)
            {
                let mut buf = [0u16; 1024];
                let mut len = buf.len() as u32;
                let sharex = QueryFullProcessImageNameW(
                    p,
                    PROCESS_NAME_WIN32,
                    windows::core::PWSTR(buf.as_mut_ptr()),
                    &mut len,
                )
                .is_ok()
                    && String::from_utf16_lossy(&buf[..len as usize])
                        .to_lowercase()
                        .contains("sharex");
                let (mut created, mut a, mut b, mut c) = Default::default();
                if sharex {
                    let age = GetProcessTimes(p, &mut created, &mut a, &mut b, &mut c)
                        .ok()
                        .map(|_| {
                            let t = |f: FILETIME| {
                                (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)
                            };
                            let now =
                                windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime(
                                );
                            Duration::from_nanos(t(now).saturating_sub(t(created)) * 100)
                        })
                        .unwrap_or_default();
                    oldest = Some(oldest.map_or(age, |o| o.max(age)));
                }
                let _ = CloseHandle(p);
            }
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    oldest
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn polls_only_while_armed_or_recording() {
        let s = Duration::from_secs;
        assert_eq!(next(false, false, s(10)), (false, true), "armed, waiting");
        assert_eq!(next(false, false, s(91)), (false, false), "never started");
        assert_eq!(next(false, true, s(200)), (true, true), "recording");
        assert_eq!(next(true, false, s(20)), (false, false), "stopped: done");
    }
}
