//! "Shut down when done": watches the downloads and copies the island shows and, once all of
//! them have ended well and stayed ended, counts down to one ordinary shutdown.
//!
//! Lives in memory only, so every start of Glass forgets it. No name of a file is kept.
use std::{
    collections::HashMap,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};
use windows::Win32::{
    Foundation::{CloseHandle, ERROR_NOT_FOUND, HANDLE},
    Security::*,
    System::{
        Power::*,
        Shutdown::*,
        SystemInformation::GetTickCount,
        SystemServices::GUID_LIDSWITCH_STATE_CHANGE,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
    UI::{
        Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
        WindowsAndMessaging::DEVICE_NOTIFY_CALLBACK,
    },
};

/// Everything must stay ended this long: a pause between two files is not the end.
pub const SETTLE: u64 = 20_000;
pub const COUNT: u64 = 60_000;
/// A countdown whose end was noticed this late slept or hung: nobody saw it, so nothing happens.
const LATE: u64 = 5_000;
/// What the island watches now: each download's number and whether it has finished, and the copy
/// windows. A download that is paused or was cancelled is not in the list.
#[derive(Clone, Copy, Debug, Default)]
pub struct Work<'a> {
    pub downloads: &'a [(u64, bool)],
    /// A copy window is up.
    pub copy: bool,
    /// Copy windows that went away unfinished, counted since the start (live/copies.rs).
    pub lost: u64,
    /// Downloads paused a while ago: they count as not finished.
    pub paused: &'a [u64],
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Around {
    /// A game has the front: cancels.
    pub game: bool,
    /// The lid was just closed: cancels.
    pub lid: bool,
    /// A full-screen video is in front: the countdown waits for its end.
    pub video: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Off,
    /// The switch is on and something still runs.
    Working,
    /// Nothing runs since then.
    Ended(u64),
    /// Shuts down then.
    Counting(u64),
    /// Something was paused, failed or cancelled.
    Unfinished,
    /// Windows would not shut down.
    Refused,
}
/// The one real thing this can do; tests put a counter here.
pub trait ShutDown {
    /// False: Windows refused.
    fn shut_down(&mut self) -> bool;
}

#[derive(Clone, Debug, Default)]
pub struct WhenDone {
    phase: Phase,
    /// Downloads seen running since the switch went on, and whether each has finished.
    seen: HashMap<u64, bool>,
    /// `Work::lost` when the switch went on.
    lost: u64,
    /// A copy went away unfinished since then.
    cut: bool,
}
impl WhenDone {
    pub fn phase(&self) -> Phase {
        self.phase
    }
    /// The switch is on: waiting for the work or counting down.
    pub fn on(&self) -> bool {
        matches!(
            self.phase,
            Phase::Working | Phase::Ended(_) | Phase::Counting(_)
        )
    }
    /// Switch on. False when nothing runs that could end.
    pub fn arm(&mut self, work: Work, now: u64) -> bool {
        *self = Self::default();
        if !work.copy && work.downloads.iter().all(|d| d.1) {
            return false;
        }
        self.phase = Phase::Working;
        self.lost = work.lost;
        self.seen.extend(work.paused.iter().map(|&id| (id, false)));
        self.look(work, now);
        true
    }
    /// Forget the wish. True when there was one, or a result on show.
    pub fn cancel(&mut self) -> bool {
        std::mem::take(self).phase != Phase::Off
    }
    /// New work, more progress, or an end.
    pub fn look(&mut self, work: Work, now: u64) {
        if !self.on() {
            return;
        }
        for &(id, finished) in work.downloads {
            // (One that had finished before the switch went on is nobody's news.)
            if !finished || self.seen.contains_key(&id) {
                self.seen.insert(id, finished);
            }
        }
        self.cut |= work.lost > self.lost;
        let running = work.copy || work.downloads.iter().any(|d| !d.1);
        self.phase = match self.phase {
            _ if running => Phase::Working,
            Phase::Working => Phase::Ended(now),
            phase => phase,
        };
    }
    /// Moves on with the time. True when what the island shows changed.
    pub fn tick(&mut self, now: u64, around: Around, act: &mut impl ShutDown) -> bool {
        if !self.on() {
            return false;
        }
        // While work still runs the wish is kept: a game or a closed lid before bed must not drop
        // it without a word. Once the work has ended, either one cancels.
        if (around.game || around.lid) && self.phase != Phase::Working {
            return self.cancel();
        }
        let next = match self.phase {
            Phase::Ended(at) if now >= at.saturating_add(SETTLE) => {
                if self.cut || self.seen.values().any(|done| !done) {
                    Phase::Unfinished
                } else if around.video {
                    return false;
                } else {
                    Phase::Counting(now + COUNT)
                }
            }
            // (Counts its whole minute again once the video is over.)
            Phase::Counting(_) if around.video => Phase::Ended(now.saturating_sub(SETTLE)),
            Phase::Counting(end) if now > end.saturating_add(LATE) => Phase::Off,
            Phase::Counting(end) if now >= end => {
                if act.shut_down() {
                    Phase::Off
                } else {
                    Phase::Refused
                }
            }
            _ => return false,
        };
        *self = Self {
            phase: next,
            lost: self.lost,
            ..Default::default()
        };
        true
    }
    /// When `tick` is next needed; nothing while work runs or a video holds the countdown.
    pub fn next(&self, now: u64) -> Option<u64> {
        match self.phase {
            Phase::Ended(at) => Some(at + SETTLE).filter(|&t| t > now),
            Phase::Counting(end) => Some(end.max(now + 1)),
            _ => None,
        }
    }
}

/// The same request as Glass's own Shut Down (controls/system.rs): not forced, so an app with
/// unsaved work can still stop it. Called straight, because the bar's command queue refuses
/// everything while the screen is locked.
pub struct Windows;
impl ShutDown for Windows {
    fn shut_down(&mut self) -> bool {
        // No test, here or in another crate's debug build, may ever get past this line.
        if cfg!(any(test, debug_assertions)) {
            return false;
        }
        // SAFETY: our own process token, closed here; then one documented call without pointers
        // that outlive it.
        unsafe {
            let mut token = HANDLE::default();
            if OpenProcessToken(
                GetCurrentProcess(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token,
            )
            .is_ok()
            {
                let mut tp = TOKEN_PRIVILEGES {
                    PrivilegeCount: 1,
                    ..Default::default()
                };
                tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
                if LookupPrivilegeValueW(
                    None,
                    windows::core::w!("SeShutdownPrivilege"),
                    &mut tp.Privileges[0].Luid,
                )
                .is_ok()
                {
                    let _ = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
                }
                let _ = CloseHandle(token);
            }
            InitiateShutdownW(None, None, 0, SHUTDOWN_POWEROFF, SHTDN_REASON_FLAG_PLANNED) == 0
        }
    }
}

/// Nobody has touched the mouse or the keyboard for a while: the countdown's card may take the
/// keyboard, so the first key cancels. Someone who types keeps his keys.
pub fn away() -> bool {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: one sized out-struct, then a clock read.
    unsafe {
        GetLastInputInfo(&mut last).as_bool()
            && GetTickCount().wrapping_sub(last.dwTime) as i32 >= 5_000
    }
}

const UNKNOWN: u32 = 2;
/// The lid as Windows last told it: 0 closed, 1 open.
static LID: AtomicU32 = AtomicU32::new(UNKNOWN);
static SHUT: AtomicBool = AtomicBool::new(false);
/// Windows tells the present state first: a lid that is already closed (a docked laptop) is not
/// one that closes.
fn lid(last: &AtomicU32, state: u32) -> bool {
    last.swap(state, Ordering::AcqRel) == 1 && state == 0
}
unsafe extern "system" fn lid_changed(
    context: *const core::ffi::c_void,
    kind: u32,
    setting: *const core::ffi::c_void,
) -> u32 {
    if kind != windows::Win32::UI::WindowsAndMessaging::PBT_POWERSETTINGCHANGE || setting.is_null()
    {
        return 0;
    }
    // SAFETY: Windows passes a valid POWERBROADCAST_SETTING; its data is one unaligned u32.
    // `context` is the boxed wake function `Lid` keeps until the registration is gone.
    unsafe {
        let data = std::ptr::addr_of!(
            (*setting.cast::<windows::Win32::System::Power::POWERBROADCAST_SETTING>()).Data
        );
        if lid(&LID, data.cast::<u32>().read_unaligned()) {
            SHUT.store(true, Ordering::Release);
            (*context.cast::<Box<dyn Fn() + Send + Sync>>())();
        }
    }
    0
}
/// Listens for the lid while it lives; asks nothing, so it costs nothing.
pub struct Lid {
    token: HPOWERNOTIFY,
    _params: Box<DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS>,
    _wake: Box<Box<dyn Fn() + Send + Sync>>,
}
impl Lid {
    pub fn watch(wake: impl Fn() + Send + Sync + 'static) -> windows::core::Result<Self> {
        LID.store(UNKNOWN, Ordering::Release);
        SHUT.store(false, Ordering::Release);
        let wake: Box<Box<dyn Fn() + Send + Sync>> = Box::new(Box::new(wake));
        let mut params = Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(lid_changed),
            Context: (&raw const *wake).cast_mut().cast(),
        });
        let mut token = std::ptr::null_mut();
        // SAFETY: both boxes live in the returned value, whose Drop ends the registration first.
        unsafe {
            PowerSettingRegisterNotification(
                &GUID_LIDSWITCH_STATE_CHANGE,
                DEVICE_NOTIFY_CALLBACK,
                HANDLE((&raw mut *params).cast()),
                &mut token,
            )
            .ok()?;
        }
        if token.is_null() {
            return Err(ERROR_NOT_FOUND.into());
        }
        Ok(Self {
            token: HPOWERNOTIFY(token as isize),
            _params: params,
            _wake: wake,
        })
    }
    /// It was closed since the last call.
    pub fn closed(&self) -> bool {
        SHUT.swap(false, Ordering::AcqRel)
    }
}
impl Drop for Lid {
    fn drop(&mut self) {
        // SAFETY: our own registration, ended once.
        let _ = unsafe { PowerSettingUnregisterNotification(self.token) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Fake(u32, bool);
    impl ShutDown for Fake {
        fn shut_down(&mut self) -> bool {
            self.0 += 1;
            !self.1
        }
    }
    const FREE: Around = Around {
        game: false,
        lid: false,
        video: false,
    };
    fn downloads(list: &[(u64, bool)]) -> Work<'_> {
        Work {
            downloads: list,
            ..Default::default()
        }
    }
    /// One download that ran and finished at 1000.
    fn ended() -> WhenDone {
        let mut w = WhenDone::default();
        assert!(w.arm(downloads(&[(1, false)]), 0));
        w.look(downloads(&[(1, true)]), 1000);
        w
    }
    /// `ended`, in its countdown (which ends at 81 000).
    fn counting() -> WhenDone {
        let mut w = ended();
        assert!(w.tick(21_000, FREE, &mut Fake::default()));
        assert_eq!(w.phase(), Phase::Counting(81_000));
        w
    }
    #[test]
    fn it_is_off_until_asked_and_needs_something_that_runs() {
        let mut act = Fake::default();
        let mut w = WhenDone::default();
        w.look(downloads(&[(1, false)]), 0);
        w.look(downloads(&[(1, true)]), 10);
        assert!(!w.tick(1_000_000, FREE, &mut act) && w.next(0).is_none());
        assert!(!w.arm(downloads(&[]), 0) && !w.arm(downloads(&[(1, true)]), 0));
        assert_eq!((w.phase(), act.0), (Phase::Off, 0));
    }
    #[test]
    fn all_work_must_end_and_stay_ended_for_twenty_seconds() {
        let mut act = Fake::default();
        let mut w = WhenDone::default();
        w.arm(downloads(&[(1, false), (2, false)]), 0);
        w.look(downloads(&[(1, true), (2, false)]), 1000);
        assert!(!w.tick(100_000, FREE, &mut act), "one still runs");
        // The first one leaves the island's list; the second ends.
        w.look(downloads(&[(2, true)]), 100_000);
        assert_eq!(w.next(100_000), Some(120_000));
        assert!(!w.tick(119_999, FREE, &mut act));
        // The next file starts inside the 20 s: from the beginning.
        w.look(downloads(&[(3, false)]), 119_999);
        assert!(!w.tick(130_000, FREE, &mut act) && w.next(130_000).is_none());
        w.look(downloads(&[(3, true)]), 140_000);
        w.look(downloads(&[]), 148_000);
        assert!(!w.tick(159_999, FREE, &mut act));
        assert!(w.tick(160_000, FREE, &mut act));
        assert_eq!(w.phase(), Phase::Counting(220_000));
        assert!(!w.tick(219_999, FREE, &mut act) && act.0 == 0);
        assert!(w.tick(220_000, FREE, &mut act) && act.0 == 1);
        assert!(
            !w.tick(220_001, FREE, &mut act) && act.0 == 1,
            "exactly once"
        );
    }
    #[test]
    fn a_paused_failed_or_cancelled_download_is_not_finished() {
        let mut act = Fake::default();
        // It leaves the list without ever having finished, alone or beside one that did.
        for rest in [&[][..], &[(2, true)]] {
            let mut w = WhenDone::default();
            w.arm(downloads(&[(1, false), (2, false)]), 0);
            w.look(downloads(&[(1, false), (2, true)]), 500);
            w.look(downloads(rest), 1000);
            assert!(w.tick(21_000, FREE, &mut act));
            assert_eq!(w.phase(), Phase::Unfinished);
            assert!(!w.tick(1_000_000, FREE, &mut act) && !w.on());
            assert!(w.cancel() && w.phase() == Phase::Off);
        }
        // Resumed in time and finished: fine.
        let mut w = WhenDone::default();
        w.arm(downloads(&[(1, false)]), 0);
        w.look(downloads(&[]), 1000);
        w.look(downloads(&[(1, false)]), 9000);
        w.look(downloads(&[(1, true)]), 10_000);
        w.tick(30_000, FREE, &mut act);
        assert_eq!(w.phase(), Phase::Counting(90_000));
        assert_eq!(act.0, 0);
    }
    #[test]
    fn a_lost_copy_or_a_paused_download_is_not_finished() {
        let copy = |lost| Work {
            copy: true,
            lost,
            ..Default::default()
        };
        let gone = |lost| Work {
            lost,
            ..Default::default()
        };
        // (Windows lost before the switch went on are no news.)
        for (after, phase) in [(3, Phase::Counting(81_000)), (4, Phase::Unfinished)] {
            let mut w = WhenDone::default();
            assert!(w.arm(copy(3), 0));
            w.look(gone(after), 1000);
            w.tick(21_000, FREE, &mut Fake::default());
            assert_eq!(w.phase(), phase);
        }
        let mut w = WhenDone::default();
        let paused = Work {
            downloads: &[(1, false)],
            paused: &[9],
            ..Default::default()
        };
        assert!(w.arm(paused, 0));
        w.look(downloads(&[(1, true)]), 1000);
        w.tick(21_000, FREE, &mut Fake::default());
        assert_eq!(w.phase(), Phase::Unfinished);
    }
    #[test]
    fn an_old_lost_copy_is_no_news_during_the_countdown() {
        let old = |list| Work {
            lost: 1,
            ..downloads(list)
        };
        let mut w = WhenDone::default();
        assert!(w.arm(old(&[(1, false)]), 0));
        w.look(old(&[(1, true)]), 1000);
        w.tick(21_000, FREE, &mut Fake::default());
        w.look(old(&[(2, false)]), 30_000);
        w.look(old(&[(2, true)]), 40_000);
        w.tick(60_000, FREE, &mut Fake::default());
        assert_eq!(w.phase(), Phase::Counting(120_000));
    }
    #[test]
    fn a_game_or_the_lid_while_work_runs_keeps_the_wish() {
        let mut act = Fake::default();
        let busy = Around {
            game: true,
            lid: true,
            ..FREE
        };
        let mut w = WhenDone::default();
        w.arm(downloads(&[(1, false)]), 0);
        assert!(!w.tick(5000, busy, &mut act) && w.phase() == Phase::Working);
        w.look(downloads(&[(1, true)]), 6000);
        assert!(w.tick(26_000, FREE, &mut act) && act.0 == 0);
        assert_eq!(w.phase(), Phase::Counting(86_000));
    }
    #[test]
    fn a_game_the_lid_and_cancel_forget_the_wish() {
        let mut act = Fake::default();
        let game = Around { game: true, ..FREE };
        let shut = Around { lid: true, ..FREE };
        for around in [game, shut] {
            for mut w in [ended(), counting()] {
                assert!(w.tick(22_000, around, &mut act));
                assert_eq!(w.phase(), Phase::Off);
                w.look(downloads(&[(1, true)]), 23_000);
                assert!(!w.tick(500_000, FREE, &mut act));
            }
            // Even in the very moment it would have happened.
            assert!(counting().tick(81_000, around, &mut act));
        }
        let mut w = counting();
        assert!(w.cancel() && !w.cancel());
        assert!(!w.tick(81_000, FREE, &mut act));
        // New work during the countdown: wait for it too.
        let mut w = counting();
        w.look(downloads(&[(7, false)]), 40_000);
        assert!(!w.tick(81_000, FREE, &mut act) && w.phase() == Phase::Working);
        assert_eq!(act.0, 0);
    }
    #[test]
    fn a_video_holds_the_countdown_and_a_sleep_ends_it() {
        let mut act = Fake::default();
        let video = Around {
            video: true,
            ..FREE
        };
        let mut w = ended();
        assert!(!w.tick(21_000, video, &mut act) && w.next(21_000).is_none());
        assert!(w.tick(500_000, FREE, &mut act));
        assert!(w.tick(510_000, video, &mut act), "a video starts");
        assert!(w.tick(600_000, FREE, &mut act));
        assert_eq!(w.phase(), Phase::Counting(660_000), "a whole minute again");
        // Slept through its end.
        assert!(w.tick(665_001, FREE, &mut act) && w.phase() == Phase::Off);
        assert_eq!(act.0, 0);
    }
    #[test]
    fn a_refusal_is_told_and_never_tried_again() {
        let mut act = Fake(0, true);
        let mut w = counting();
        assert!(w.tick(81_000, FREE, &mut act) && w.phase() == Phase::Refused);
        assert!(!w.tick(82_000, FREE, &mut act) && act.0 == 1);
    }
    #[test]
    fn tests_cannot_shut_down() {
        assert!(!Windows.shut_down());
    }
    #[test]
    fn only_a_lid_that_closes_counts() {
        let last = AtomicU32::new(UNKNOWN);
        assert!(!lid(&last, 0), "already closed on a dock");
        assert!(!lid(&last, 1) && lid(&last, 0) && !lid(&last, 0));
    }
}
