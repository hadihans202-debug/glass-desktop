//! OLED rest: when the bar, the Dock and the widgets dim. The shell's corner loop works it out
//! once ([`Rest`]) and [`publish`]es it; the surfaces live in other processes and read it here.
//! Also [`Board`], the few numbers one Glass process tells the others.
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicI32, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HANDLE, INVALID_HANDLE_VALUE, RECT, WAIT_OBJECT_0},
        System::{
            Memory::{CreateFileMappingW, FILE_MAP_ALL_ACCESS, MapViewOfFile, PAGE_READWRITE},
            SystemInformation::GetTickCount,
            Threading::{CreateEventW, INFINITE, ResetEvent, SetEvent, WaitForMultipleObjects},
        },
        UI::{
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            WindowsAndMessaging::{GetForegroundWindow, GetWindowRect},
        },
    },
    core::HSTRING,
};

/// The values on one board.
pub(crate) const CELLS: usize = 6;
/// Named shared memory holding a sequence number and [`CELLS`] values, with two manual-reset
/// events: a listener at generation `g` sleeps on the one the next write sets, so every
/// process wakes and none polls. One writer process.
pub(crate) struct Board {
    cells: &'static [AtomicI32; CELLS + 1],
    events: [OwnedHandle; 2],
    _map: OwnedHandle,
}
fn raw(h: &OwnedHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}
impl Board {
    pub(crate) fn open(name: &str) -> Option<Self> {
        // A test must not talk to the running Glass.
        let own = if cfg!(test) {
            format!(".{}", std::process::id())
        } else {
            String::new()
        };
        let named = |part: &str| HSTRING::from(format!(r"Local\GlassV2.Board.{name}{part}{own}"));
        let size = size_of::<[AtomicI32; CELLS + 1]>();
        // SAFETY: a page-file backed mapping of exactly the array's size, zeroed by Windows when
        // new. The view stays mapped for the life of the process, so the reference is 'static;
        // every access through it is atomic.
        unsafe {
            let map = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                None,
                PAGE_READWRITE,
                0,
                size as u32,
                &named(""),
            )
            .ok()?;
            let map = OwnedHandle::from_raw_handle(map.0);
            let view = MapViewOfFile(raw(&map), FILE_MAP_ALL_ACCESS, 0, 0, size);
            let cells = view.Value.cast::<[AtomicI32; CELLS + 1]>().as_ref()?;
            let event = |i: &str| {
                CreateEventW(None, true, false, &named(i))
                    .ok()
                    .map(|h| OwnedHandle::from_raw_handle(h.0))
            };
            Some(Self {
                cells,
                events: [event(".0")?, event(".1")?],
                _map: map,
            })
        }
    }
    /// The board of this name, opened once and kept.
    pub(crate) fn shared(
        cell: &'static OnceLock<Option<Self>>,
        name: &str,
    ) -> Option<&'static Self> {
        cell.get_or_init(|| Self::open(name)).as_ref()
    }
    pub(crate) fn generation(&self) -> u32 {
        (self.cells[0].load(Ordering::SeqCst) as u32) / 2
    }
    pub(crate) fn read(&self) -> [i32; CELLS] {
        let mut out = [0; CELLS];
        // A writer is never caught for long; give up on a dead one's half write.
        for _ in 0..1000 {
            let before = self.cells[0].load(Ordering::SeqCst);
            for (value, cell) in out.iter_mut().zip(&self.cells[1..]) {
                *value = cell.load(Ordering::SeqCst);
            }
            if before & 1 == 0 && self.cells[0].load(Ordering::SeqCst) == before {
                break;
            }
            std::hint::spin_loop();
        }
        out
    }
    /// True when the values differed: only then is anyone woken.
    pub(crate) fn write(&self, values: [i32; CELLS]) -> bool {
        if self.read() == values {
            return false;
        }
        let seq = self.cells[0].load(Ordering::SeqCst) | 1;
        self.cells[0].store(seq, Ordering::SeqCst);
        for (value, cell) in values.iter().zip(&self.cells[1..]) {
            cell.store(*value, Ordering::SeqCst);
        }
        self.cells[0].store(seq.wrapping_add(1), Ordering::SeqCst);
        let now = self.generation() as usize;
        // SAFETY: our own two events.
        unsafe {
            let _ = ResetEvent(raw(&self.events[(now + 1) & 1]));
            let _ = SetEvent(raw(&self.events[now & 1]));
        }
        true
    }
    /// `wake` runs on a thread of its own after each change, until the [`Watch`] is dropped.
    pub(crate) fn watch(&'static self, wake: impl Fn() + Send + 'static) -> Watch {
        // SAFETY: an unnamed manual-reset event with one owner (shared with the thread).
        let stop = unsafe { CreateEventW(None, true, false, None) }
            .ok()
            // SAFETY: just created.
            .map(|h| Arc::new(unsafe { OwnedHandle::from_raw_handle(h.0) }));
        let Some(stop) = stop else {
            return Watch(None);
        };
        let (own, mut seen) = (stop.clone(), self.generation());
        let worker = crate::named("glass-board", move || {
            loop {
                let next = &self.events[(seen as usize + 1) & 1];
                // SAFETY: both handles live as long as this thread.
                let woke =
                    unsafe { WaitForMultipleObjects(&[raw(&own), raw(next)], false, INFINITE) };
                if woke.0 != WAIT_OBJECT_0.0 + 1 {
                    return;
                }
                let now = self.generation();
                if now == seen {
                    // Set before the sequence number showed: look again in a moment.
                    std::thread::sleep(Duration::from_millis(1));
                    continue;
                }
                seen = now;
                wake();
            }
        });
        Watch(Some((stop, Some(worker))))
    }
}
/// A listener; dropping it stops the calls.
pub struct Watch(Option<(Arc<OwnedHandle>, Option<std::thread::JoinHandle<()>>)>);
impl Drop for Watch {
    fn drop(&mut self) {
        if let Some((stop, worker)) = &mut self.0 {
            // SAFETY: our own event; the thread ends at once.
            unsafe {
                let _ = SetEvent(raw(stop));
            }
            if let Some(w) = worker.take() {
                let _ = w.join();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    #[default]
    Awake,
    /// One window has stayed still for a long time.
    Still,
    /// Nobody has touched anything.
    Idle,
}
pub const IDLE: Duration = Duration::from_secs(180);
pub const STILL: Duration = Duration::from_secs(600);
/// A window and its frame.
pub type Front = Option<(isize, [i32; 4])>;
#[derive(Default)]
pub struct Rest {
    front: Front,
    since: Option<Instant>,
}
impl Rest {
    /// Pure. `idle`: time without input; `front`: the window in front and its frame; `may`:
    /// the switches are on, no game holds the screen and it is lit.
    pub fn step(&mut self, now: Instant, idle: Duration, front: Front, may: bool) -> Level {
        if !may {
            *self = Self::default();
            return Level::Awake;
        }
        if front != self.front || self.since.is_none() {
            (self.front, self.since) = (front, Some(now));
        }
        let still = self
            .since
            .is_some_and(|at| now.saturating_duration_since(at) >= STILL);
        if idle >= IDLE {
            Level::Idle
        } else if front.is_some() && still {
            Level::Still
        } else {
            Level::Awake
        }
    }
}
/// The Dock's 1 px steps along its own edge, one every 10 minutes.
pub fn shift_at(running: Duration) -> i32 {
    const STEPS: [i32; 8] = [0, 1, 2, 1, 0, -1, -2, -1];
    STEPS[(running.as_secs() / 600 % 8) as usize]
}
/// Time without input. An input tick ahead of the clock is "just now", not 49 days.
fn idle_from(now: u32, last: u32) -> Duration {
    let gone = now.wrapping_sub(last);
    Duration::from_millis(if gone > u32::MAX / 2 {
        0
    } else {
        u64::from(gone)
    })
}
pub fn idle() -> Duration {
    let mut last = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: a sized local and the tick count.
    unsafe {
        if !GetLastInputInfo(&mut last).as_bool() {
            return Duration::ZERO;
        }
        idle_from(GetTickCount(), last.dwTime)
    }
}
/// The window in front and where it stands.
pub fn front() -> Front {
    // SAFETY: read-only queries of a borrowed handle into a local.
    unsafe {
        let window = GetForegroundWindow();
        let mut r = RECT::default();
        (!window.0.is_null() && GetWindowRect(window, &mut r).is_ok())
            .then_some((window.0 as isize, [r.left, r.top, r.right, r.bottom]))
    }
}

static REST: OnceLock<Option<Board>> = OnceLock::new();
fn board() -> Option<&'static Board> {
    Board::shared(&REST, "Rest")
}
/// What the shell last published; Awake until it does.
pub fn level() -> Level {
    match board().map_or(0, |b| b.read()[0]) {
        1 => Level::Still,
        2 => Level::Idle,
        _ => Level::Awake,
    }
}
/// The Dock's step, -2..=2.
pub fn shift() -> i32 {
    board().map_or(0, |b| b.read()[1].clamp(-2, 2))
}
/// Bumped on each change.
pub fn generation() -> u32 {
    board().map_or(0, Board::generation)
}
/// Tells every listener, only when something changed.
pub fn publish(level: Level, shift: i32) {
    if let Some(b) = board() {
        let mut values = [0; CELLS];
        (values[0], values[1]) = (level as i32, shift);
        b.write(values);
    }
}
/// `wake` runs (on the watcher's thread) after each change: keep it cheap.
#[must_use]
pub fn subscribe(wake: impl Fn() + Send + 'static) -> Watch {
    board().map_or(Watch(None), |b| b.watch(wake))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn rest_follows_input_and_the_front_window() {
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let (here, moved) = (Some((1, [0, 0, 10, 10])), Some((1, [5, 0, 15, 10])));
        let quiet = Duration::from_secs(1);
        let mut r = Rest::default();
        assert_eq!(r.step(t, quiet, here, true), Level::Awake);
        assert_eq!(r.step(at(599), quiet, here, true), Level::Awake);
        assert_eq!(r.step(at(600), quiet, here, true), Level::Still);
        assert_eq!(
            r.step(at(601), IDLE, here, true),
            Level::Idle,
            "Idle beats Still"
        );
        assert_eq!(
            r.step(at(602), quiet, here, true),
            Level::Still,
            "input ends Idle"
        );
        assert_eq!(r.step(at(603), quiet, moved, true), Level::Awake);
        assert_eq!(
            r.step(at(2000), quiet, Some((2, [0; 4])), true),
            Level::Awake
        );
        assert_eq!(r.step(at(2001), IDLE, moved, false), Level::Awake);
        assert_eq!(r.step(at(2002), quiet, None, true), Level::Awake);
        assert_eq!(
            r.step(at(9999), quiet, None, true),
            Level::Awake,
            "no window"
        );
        assert_eq!(idle_from(5, 10), Duration::ZERO);
        assert_eq!(idle_from(10, u32::MAX), Duration::from_millis(11));
    }
    #[test]
    fn the_dock_steps_one_pixel_and_comes_home() {
        let steps: Vec<i32> = (0..=8)
            .map(|i| shift_at(Duration::from_secs(600 * i)))
            .collect();
        assert!(steps.windows(2).all(|w| (w[0] - w[1]).abs() == 1));
        assert!(steps.iter().all(|s| s.abs() <= 2));
        assert_eq!((steps[0], steps[8]), (0, 0));
    }
    #[test]
    fn listeners_hear_each_change_once() {
        let (tx, rx) = mpsc::channel();
        let watch = subscribe(move || {
            let _ = tx.send((level(), shift()));
        });
        let heard = || rx.recv_timeout(Duration::from_secs(2)).ok();
        publish(Level::Idle, 1);
        assert_eq!(heard(), Some((Level::Idle, 1)));
        publish(Level::Idle, 1);
        assert!(
            rx.recv_timeout(Duration::from_millis(100)).is_err(),
            "same: silent"
        );
        let before = generation();
        publish(Level::Awake, 0);
        assert_eq!(heard(), Some((Level::Awake, 0)));
        assert_eq!(generation(), before + 1);
        publish(Level::Still, 0);
        assert_eq!(heard(), Some((Level::Still, 0)));
        drop(watch);
        publish(Level::Awake, 0);
        assert!(heard().is_none());
    }
}
