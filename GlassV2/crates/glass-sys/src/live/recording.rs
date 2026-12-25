//! A ShareX screen recording in progress (V1 ShareX.Recording): ShareX records with ffmpeg,
//! so while ShareX's ffmpeg runs a recording is on. A ShareX window showing (the copies hook)
//! arms a 2 s check of the process list, kept while ffmpeg runs, else stopped after 90 s. The
//! list costs over 10 ms to read, so it is read only when a program started or ended.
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
    /// The process ids at the last look.
    pids: Vec<u32>,
}
impl Recording {
    /// One look at the start, for a recording that already runs. Only a ShareX window arms more.
    pub(super) fn new(now: Instant) -> Self {
        Self {
            next: Some(now),
            ..Default::default()
        }
    }
    pub(super) fn due(&self) -> Option<Instant> {
        self.next
    }
    pub(super) fn arm(&mut self, now: Instant) {
        self.armed = Some(now);
        self.next.get_or_insert(now);
    }
    pub(super) fn read(&mut self, now: Instant) -> Option<Instant> {
        let pids = processes();
        // The same programs as last time (an unread list counts as new): the same answer.
        if !pids.is_empty() && pids == self.pids && self.keeps(now) {
            self.next = Some(now + POLL);
            return self.since;
        }
        self.pids = pids;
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
    /// With nothing started or ended, the next look is still due.
    fn keeps(&self, now: Instant) -> bool {
        let armed = self
            .armed
            .map_or(ARMED, |a| now.saturating_duration_since(a));
        next(self.since.is_some(), self.since.is_some(), armed).1
    }
}
/// Every process id (empty: not read).
fn processes() -> Vec<u32> {
    let mut ids = vec![0u32; 4096];
    let mut bytes = 0;
    // SAFETY: a writable buffer with its size in bytes.
    let read = unsafe {
        windows::Win32::System::ProcessStatus::EnumProcesses(
            ids.as_mut_ptr(),
            (ids.len() * 4) as u32,
            &mut bytes,
        )
    };
    ids.truncate(if read.is_ok() { bytes as usize / 4 } else { 0 });
    ids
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
    fn one_look_at_the_start_and_no_list_while_no_program_changed() {
        let t = Instant::now();
        let mut r = Recording::new(t);
        assert_eq!(r.due(), Some(t));
        // (ffmpeg of a ShareX recording cannot run under a test)
        assert_eq!(r.read(t), None);
        assert_eq!(r.due(), None, "no ShareX window came: no more looks");
        r.arm(t);
        assert_eq!(r.due(), Some(t));
        assert!(!r.pids.is_empty() && r.keeps(t + POLL));
        assert!(!r.keeps(t + ARMED), "the last look reads the list");
    }
    #[test]
    fn polls_only_while_armed_or_recording() {
        let s = Duration::from_secs;
        assert_eq!(next(false, false, s(10)), (false, true), "armed, waiting");
        assert_eq!(next(false, false, s(91)), (false, false), "never started");
        assert_eq!(next(false, true, s(200)), (true, true), "recording");
        assert_eq!(next(true, false, s(20)), (false, false), "stopped: done");
    }
}
