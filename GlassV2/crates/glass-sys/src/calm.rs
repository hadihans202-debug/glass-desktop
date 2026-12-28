//! Windows' efficiency mode for one running process (Task Manager's green leaf): the cooler,
//! slower power mode plus the lowest priority class. ModePicker sets it and puts it back; the
//! Dock may ask `is_calm` for its badge.
use std::{
    cell::Cell,
    mem::size_of,
    time::{Duration, Instant},
};
use windows::Win32::{Foundation::*, System::Threading::*};

const ECO: u32 = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;

/// How Windows runs a process: its priority class and its power throttling masks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Power {
    pub class: u32,
    pub control: u32,
    pub state: u32,
}
impl Power {
    pub const NORMAL: Self = Self {
        class: NORMAL_PRIORITY_CLASS.0,
        control: 0,
        state: 0,
    };
    pub fn eco(self) -> bool {
        self.control & self.state & ECO != 0
    }
    pub fn idle(self) -> bool {
        self.class == IDLE_PRIORITY_CLASS.0
    }
    pub fn calm(self) -> bool {
        self.eco() && self.idle()
    }
    /// The same process calmed; throttling bits that are not ours stay.
    pub fn calmed(self) -> Self {
        Self {
            class: IDLE_PRIORITY_CLASS.0,
            control: self.control | ECO,
            state: self.state | ECO,
        }
    }
}

/// A process handle, closed on drop.
struct Process(HANDLE);
impl Process {
    fn open(pid: u32, rights: PROCESS_ACCESS_RIGHTS) -> Option<Self> {
        // SAFETY: plain values; the handle is owned by the result.
        unsafe { OpenProcess(rights, false, pid) }.ok().map(Self)
    }
    /// When it started (FILETIME), while it still runs.
    fn started(&self) -> Option<u64> {
        let mut t = [FILETIME::default(); 4];
        let [made, exit, kernel, user] = &mut t;
        let mut code = 0;
        // SAFETY: an open handle; four writable FILETIMEs and one u32.
        unsafe {
            GetProcessTimes(self.0, made, exit, kernel, user).ok()?;
            GetExitCodeProcess(self.0, &mut code).ok()?;
        }
        (code == STILL_ACTIVE.0 as u32)
            .then(|| u64::from(t[0].dwHighDateTime) << 32 | u64::from(t[0].dwLowDateTime))
    }
    fn power(&self) -> Option<Power> {
        let mut s = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ..Default::default()
        };
        // SAFETY: an open handle; the buffer is the size it says.
        unsafe {
            let class = GetPriorityClass(self.0);
            // An older Windows can't read it back: 0 and 0, Windows decides, as every app starts.
            if GetProcessInformation(
                self.0,
                ProcessPowerThrottling,
                (&raw mut s).cast(),
                size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            )
            .is_err()
            {
                (s.ControlMask, s.StateMask) = (0, 0);
            }
            (class != 0).then_some(Power {
                class,
                control: s.ControlMask,
                state: s.StateMask,
            })
        }
    }
    fn set(&self, p: Power) -> bool {
        let s = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: p.control,
            StateMask: p.state,
        };
        // SAFETY: an open handle; the buffer is the size it says.
        unsafe {
            SetPriorityClass(self.0, PROCESS_CREATION_FLAGS(p.class)).is_ok()
                && SetProcessInformation(
                    self.0,
                    ProcessPowerThrottling,
                    (&raw const s).cast(),
                    size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
                )
                .is_ok()
        }
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the sole owner of a successful OpenProcess.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// When a running process started, and how it runs now.
pub fn read(pid: u32) -> Option<(u64, Power)> {
    let p = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    Some((p.started()?, p.power()?))
}
/// Runs process `pid` as `power` says, only if it is still the one that began at `started`
/// (Windows reuses numbers). Half a change is taken back.
pub fn write(pid: u32, started: u64, power: Power) -> bool {
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION;
    let Some(p) = Process::open(pid, rights).filter(|p| p.started() == Some(started)) else {
        return false;
    };
    let Some(before) = p.power() else {
        return false;
    };
    let ok = p.set(power);
    if !ok {
        p.set(before);
    }
    ok
}
/// The process runs calmed now. One read, nothing is changed: ask when a list of windows is
/// built, never on a timer.
pub fn is_calm(pid: u32) -> bool {
    read(pid).is_some_and(|(_, p)| p.calm())
}

thread_local! {static BOOSTED: Cell<Option<Instant>> = const { Cell::new(None) };}
const BOOST: Duration = Duration::from_secs(1);

/// The opposite of calm, for one second and this thread only: a panel is being built or shown,
/// so Windows is asked not to slow it down. Never over a game.
/// `GLASS_NO_BOOST=1` turns it off, to measure what it gives.
pub fn boost() {
    if std::env::var_os("GLASS_NO_BOOST").is_some() || crate::desktop::game_holds_screen() {
        return;
    }
    boost_at(Instant::now());
}
fn boost_at(now: Instant) {
    if speed(ECO) {
        BOOSTED.set(Some(now + BOOST));
    }
}
/// Gives the boost back: Windows decides again. Call it when the panel is parked or dropped.
pub fn unboost() {
    if BOOSTED.take().is_some() {
        speed(0);
    }
}
/// For the thread's message wait: the boost ends by itself. Returns `timeout`, shortened to the
/// end of a running boost.
pub fn settle(timeout: Duration) -> Duration {
    settle_at(Instant::now(), timeout)
}
fn settle_at(now: Instant, timeout: Duration) -> Duration {
    match BOOSTED.get() {
        Some(end) if now < end => timeout.min(end - now),
        _ => {
            unboost();
            timeout
        }
    }
}
/// `control` `ECO` with an empty state: "never slow this thread"; 0: Windows decides.
fn speed(control: u32) -> bool {
    let s = THREAD_POWER_THROTTLING_STATE {
        Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: control,
        StateMask: 0,
    };
    // SAFETY: this thread's pseudo handle; the buffer is the size it says.
    unsafe {
        SetThreadInformation(
            GetCurrentThread(),
            ThreadPowerThrottling,
            (&raw const s).cast(),
            size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On this test's own process only.
    #[test]
    fn calm_and_back_on_our_own_process() {
        let me = std::process::id();
        let (started, before) = read(me).expect("ourselves");
        assert!(!is_calm(me));
        assert!(!write(me, started + 1, before.calmed()), "another process");
        assert!(!is_calm(me));
        assert!(write(me, started, before.calmed()));
        assert!(is_calm(me));
        // A program started now takes the low priority with it, but not the power mode.
        use std::os::windows::process::CommandExt;
        let mut child = std::process::Command::new("cmd.exe")
            .creation_flags(CREATE_NO_WINDOW.0)
            .args(["/d", "/c", "pause"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("cmd");
        let born = read(child.id()).map(|r| r.1);
        assert!(write(me, started, before));
        drop(child.stdin.take());
        let _ = child.wait();
        assert_eq!(read(me), Some((started, before)));
        assert!(born.is_some_and(|p| p.idle() && !p.eco()), "{born:?}");
        assert_eq!(read(child.id()).map(|r| r.0), None, "it has ended");
    }

    #[test]
    fn a_boost_shortens_the_wait_and_ends_by_itself() {
        let long = Duration::from_secs(60);
        let now = Instant::now();
        assert_eq!(settle_at(now, long), long, "no boost, no change");
        boost_at(now);
        assert_eq!(settle_at(now, long), BOOST);
        let short = Duration::from_millis(5);
        assert_eq!(settle_at(now, short), short);
        assert_eq!(settle_at(now + BOOST, long), long);
        assert!(BOOSTED.get().is_none(), "given back");
        boost_at(now);
        unboost();
        assert_eq!(settle_at(now, long), long);
    }

    #[test]
    fn other_throttling_bits_stay() {
        let p = Power {
            class: ABOVE_NORMAL_PRIORITY_CLASS.0,
            control: 4,
            state: 4,
        };
        let c = p.calmed();
        assert_eq!((c.control, c.state), (4 | ECO, 4 | ECO));
        assert!(c.calm() && !p.calm() && !p.eco());
        // Told to run at full speed is not calm.
        assert!(
            !Power {
                control: ECO,
                state: 0,
                ..c
            }
            .calm()
        );
    }
}
