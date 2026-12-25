//! The agenda (`agenda`: calendar links and reminders) with the owner's Google events beside it.
//! One worker reads Google at most every 15 minutes and when the calendar panel opens; never in
//! a game, with the screen off or on a metered connection. Events stay in memory only.
use crate::{
    agenda::{self, Event},
    gcal_api::{self as api, Trouble},
    gcal_quick as quick,
};
use std::{
    cell::RefCell,
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const EVERY: Duration = Duration::from_secs(900);
/// Opening the panel again within a minute reads nothing.
const AGAIN: Duration = Duration::from_secs(60);

enum Ask {
    /// The calendar panel opened.
    Opened,
    /// The settings file was saved.
    Saved,
    Add(quick::Plan),
}
#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Adding {
    #[default]
    Idle,
    Busy,
    Done,
    Failed(&'static str),
}
#[derive(Default)]
struct Shared {
    items: Arc<Vec<Event>>,
    trouble: Option<Trouble>,
    /// The saved sign-in was looked for.
    looked: bool,
    adding: Adding,
    sinks: Vec<Weak<Sink>>,
}
struct Sink {
    fresh: AtomicBool,
    wake: Box<dyn Fn() + Send + Sync>,
}
struct Reader {
    ask: mpsc::Sender<Ask>,
    shared: Mutex<Shared>,
}
impl Reader {
    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Change what is known; the listeners hear only of a real change.
    fn set(&self, change: impl FnOnce(&mut Shared)) {
        let mut s = self.shared();
        let before = (s.items.clone(), s.trouble, s.looked, s.adding);
        change(&mut s);
        if before == (s.items.clone(), s.trouble, s.looked, s.adding) {
            return;
        }
        let sinks: Vec<_> = s.sinks.iter().filter_map(Weak::upgrade).collect();
        drop(s);
        for sink in sinks {
            sink.fresh.store(true, Ordering::Release);
            (sink.wake)();
        }
    }
}
static SHARED: Mutex<Weak<Reader>> = Mutex::new(Weak::new());
fn reader() -> Option<Arc<Reader>> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner()).upgrade()
}

pub struct Feed {
    agenda: agenda::Feed,
    /// The agenda's own last list.
    base: RefCell<Vec<Event>>,
    sink: Arc<Sink>,
    reader: Arc<Reader>,
}
impl Feed {
    /// The whole list again when either side changed.
    pub fn try_recv(&self) -> Result<Vec<Event>, mpsc::TryRecvError> {
        let own = self.agenda.try_recv().ok();
        let fresh = self.sink.fresh.swap(false, Ordering::AcqRel);
        if own.is_none() && !fresh {
            return Err(mpsc::TryRecvError::Empty);
        }
        let mut base = self.base.borrow_mut();
        if let Some(own) = own {
            *base = own;
        }
        Ok(merge(&base, &self.reader.shared().items))
    }
}
/// `agenda::start` with Google's events in the same list. The two threads that listen share
/// one worker; it ends with the last of them.
pub fn start(wake: impl Fn() + Send + Sync + 'static) -> Feed {
    let wake = Arc::new(wake);
    let other = wake.clone();
    let agenda = agenda::start(move || other());
    let mut shared = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let reader = shared.upgrade().unwrap_or_else(|| {
        let (ask, asked) = mpsc::channel();
        let reader = Arc::new(Reader {
            ask,
            shared: Mutex::default(),
        });
        *shared = Arc::downgrade(&reader);
        let weak = shared.clone();
        crate::named("google calendar", move || run(&weak, &asked));
        reader
    });
    let sink = Arc::new(Sink {
        fresh: AtomicBool::new(true),
        wake: Box::new(move || wake()),
    });
    let mut state = reader.shared();
    state.sinks.retain(|s| s.strong_count() > 0);
    state.sinks.push(Arc::downgrade(&sink));
    drop(state);
    Feed {
        agenda,
        base: RefCell::default(),
        sink,
        reader,
    }
}
/// The calendar panel opens: look again, unless that was just done.
pub fn opened() {
    if let Some(r) = reader() {
        let _ = r.ask.send(Ask::Opened);
    }
}
/// The settings file was saved: the "Google Calendar events" switch may have changed.
pub fn saved() {
    if let Some(r) = reader() {
        let _ = r.ask.send(Ask::Saved);
    }
}
/// The switch in Settings, on until it is turned off.
fn switched_on(settings: &str) -> bool {
    !matches!(
        crate::quick::value(settings, "google_calendar"),
        Some("0" | "false" | "off")
    )
}
/// What the calendar panel says about Google ("" when all is well).
pub fn note() -> &'static str {
    reader()
        .and_then(|r| r.shared().trouble)
        .map_or("", Trouble::line)
}
/// A sign-in is there and Google takes it: the panel offers "add an event".
pub fn signed_in() -> bool {
    reader().is_some_and(|r| {
        let s = r.shared();
        s.looked && !matches!(s.trouble, Some(Trouble::NoSignIn | Trouble::Expired))
    })
}

/// Both lists as one, soonest first. The same event can come from a calendar link too: Google's
/// own is the newer one.
fn merge(own: &[Event], google: &[Event]) -> Vec<Event> {
    let known: std::collections::HashSet<_> = google
        .iter()
        .flat_map(|g| [(g.id, ""), (g.start as u64, g.title.as_str())])
        .collect();
    let twin =
        |e: &Event| known.contains(&(e.id, "")) || known.contains(&(e.start as u64, &e.title[..]));
    let mut all: Vec<_> = own
        .iter()
        .filter(|e| e.reminder || !twin(e))
        .chain(google)
        .cloned()
        .collect();
    all.sort_by_key(|e| e.start);
    all
}

fn metered() -> bool {
    use windows::Networking::Connectivity::{NetworkCostType, NetworkInformation};
    NetworkInformation::GetInternetConnectionProfile()
        .and_then(|p| p.GetConnectionCost())
        .is_ok_and(|c| {
            c.NetworkCostType()
                .is_ok_and(|t| matches!(t, NetworkCostType::Fixed | NetworkCostType::Variable))
                || c.Roaming().unwrap_or(false)
        })
}
fn may_read(game: bool, dark: bool, metered: bool) -> bool {
    !game && !dark && !metered
}
/// When the worker reads: now if it is due, or the panel opened and the last look is old enough.
fn due(now: Instant, next: Instant, opened: bool, last: Option<Instant>) -> bool {
    now >= next || opened && last.is_none_or(|t| now.duration_since(t) >= AGAIN)
}
/// The next look: 15 minutes after a good one (or with nothing to sign in with). After no answer,
/// or when this was no time to ask (game, dark screen, metered), about a minute, ever slower.
fn wait_after(missed: u32) -> Duration {
    match missed {
        0 => EVERY,
        n => EVERY.min(AGAIN * (1 << (n - 1).min(4))),
    }
}
fn run(weak: &Weak<Reader>, asked: &mpsc::Receiver<Ask>) {
    let mut client = api::Client::default();
    let mut next = Instant::now();
    // The last time Google was asked, not the last time that was put off.
    let mut last = None;
    let mut opened = false;
    let mut missed = 0;
    let mut on = switched_on(&crate::settings_text());
    loop {
        let Some(reader) = weak.upgrade() else { return };
        let now = Instant::now();
        if due(now, next, std::mem::take(&mut opened), last) {
            let may = may_read(
                crate::desktop::game_holds_screen() || crate::desktop::game_foreground(),
                crate::screen::off(),
                metered(),
            );
            if !on {
                off(&reader);
                missed = 0;
            } else {
                if may {
                    last = Some(now);
                }
                read(&reader, &mut client, api::saved(), may, &mut api::send);
                let trouble = reader.shared().trouble;
                let lost = trouble == Some(Trouble::NoAnswer)
                    || !may && trouble != Some(Trouble::NoSignIn);
                missed = if lost { missed + 1 } else { 0 };
            }
            next = now + wait_after(missed);
        }
        drop(reader);
        match asked.recv_timeout(next.saturating_duration_since(Instant::now())) {
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Ok(Ask::Opened) => opened = true,
            Ok(Ask::Saved) => {
                if on != switched_on(&crate::settings_text()) {
                    on = !on;
                    (next, last, missed) = (Instant::now(), None, 0);
                }
            }
            Ok(Ask::Add(plan)) => {
                let Some(reader) = weak.upgrade() else { return };
                add(&reader, &mut client, api::saved(), &plan, &mut api::send);
            }
        }
    }
}
/// Switched off: nothing is shown or offered, and Google is not asked.
fn off(reader: &Reader) {
    reader.set(|s| {
        s.items = Arc::default();
        (s.trouble, s.looked, s.adding) = (None, false, Adding::Idle);
    });
}
type Web<'a> = dyn FnMut(&api::Ask) -> api::Answer + 'a;
/// One look: at the saved sign-in always, at Google if it `may`.
fn read(
    reader: &Reader,
    client: &mut api::Client,
    signed: Option<api::SignIn>,
    may: bool,
    web: &mut Web,
) {
    let Some(signed) = signed else {
        reader.set(|s| {
            s.items = Arc::default();
            (s.trouble, s.looked) = (Some(Trouble::NoSignIn), true);
        });
        return;
    };
    let got = may.then(|| client.events(&signed, crate::notifications::now(), web));
    reader.set(|s| {
        s.looked = true;
        match got {
            Some(Ok(items)) => (s.items, s.trouble) = (Arc::new(items), None),
            // What was read before stays.
            Some(Err(why)) => s.trouble = Some(why),
            None if s.trouble == Some(Trouble::NoSignIn) => s.trouble = None,
            None => {}
        }
    });
}
fn add(
    reader: &Reader,
    client: &mut api::Client,
    signed: Option<api::SignIn>,
    plan: &quick::Plan,
    web: &mut Web,
) {
    let made = signed
        .ok_or(Trouble::NoSignIn)
        .and_then(|s| client.add(&s, plan, web));
    reader.set(|s| match made {
        Ok(event) => {
            // Shown at once, without another read.
            Arc::make_mut(&mut s.items).extend(event);
            s.adding = Adding::Done;
        }
        Err(why) => {
            // (No answer is not "not added": the owner looks before he tries again.)
            s.adding = Adding::Failed(if why == Trouble::NoAnswer {
                "No answer from Google. Look before you add it again"
            } else {
                why.line()
            });
        }
    });
}

/// The calendar panel's "add an event" field.
#[derive(Default)]
pub struct Draft {
    text: String,
}
impl Draft {
    pub fn text(&self) -> &str {
        &self.text
    }
    /// A typed character (WM_CHAR); Enter adds the event. `day`: the day picked in the panel.
    pub fn key(&mut self, c: u16, day: (i32, u32, u32)) {
        if c == 13 {
            return self.add(day);
        }
        if busy() {
            return;
        }
        match c {
            8 => _ = self.text.pop(),
            // Ctrl+V.
            22 if !cfg!(test) => {
                self.push(&crate::lyrics_paste::read().unwrap_or_default());
            }
            _ => self.push(&char::from_u32(c.into()).map_or(String::new(), String::from)),
        }
        // What the last one came to is read by now.
        if let Some(r) = reader() {
            r.set(|s| s.adding = Adding::Idle);
        }
    }
    fn push(&mut self, more: &str) {
        let room = 200usize.saturating_sub(self.text.chars().count());
        self.text
            .extend(more.chars().filter(|c| !c.is_control()).take(room));
    }
    pub fn add(&mut self, day: (i32, u32, u32)) {
        let Some(r) = reader() else { return };
        // (Enter twice on a slow network: one event, not two.)
        if busy() {
            return;
        }
        let plan = quick::parse(&self.text, quick::now(), quick::days(day.0, day.1, day.2));
        let Some(plan) = plan else {
            return r.set(|s| {
                s.adding = Adding::Failed("Add what, and when? Try: lunch fri 1pm");
            });
        };
        r.set(|s| s.adding = Adding::Busy);
        if r.ask.send(Ask::Add(plan)).is_err() {
            r.set(|s| s.adding = Adding::Failed(Trouble::NoAnswer.line()));
        }
    }
    /// A new list came: once the event is in it the field is empty again.
    pub fn settle(&mut self) {
        if reader().is_some_and(|r| r.shared().adding == Adding::Done) {
            self.text.clear();
        }
    }
    /// The line under the field, and whether it tells of a failure.
    pub fn line(&self, day: (i32, u32, u32)) -> (String, bool) {
        let adding = reader().map_or(Adding::Idle, |r| r.shared().adding);
        match adding {
            Adding::Busy => ("Adding\u{2026}".into(), false),
            Adding::Done => ("Added to Google Calendar".into(), false),
            Adding::Failed(why) => (why.into(), true),
            Adding::Idle => {
                let day = quick::days(day.0, day.1, day.2);
                let line = if self.text.trim().is_empty() {
                    "e.g. lunch fri 1pm".into()
                } else {
                    quick::parse(&self.text, quick::now(), day)
                        .map_or("Needs a title, e.g. lunch fri 1pm".into(), |p| {
                            quick::preview(&p)
                        })
                };
                (line, false)
            }
        }
    }
}
pub fn busy() -> bool {
    reader().is_some_and(|r| r.shared().adding == Adding::Busy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gcal_api::tests::signed;

    const DAY: (i32, u32, u32) = (2026, 12, 25);
    fn made(id: u64, start: i64, title: &str, reminder: bool) -> Event {
        Event {
            id,
            title: title.into(),
            start,
            end: start + 1,
            join: None,
            reminder,
        }
    }
    fn fresh() -> (Arc<Reader>, mpsc::Receiver<Ask>) {
        let (ask, asked) = mpsc::channel();
        let shared = Mutex::default();
        (Arc::new(Reader { ask, shared }), asked)
    }
    #[test]
    fn the_same_event_from_a_link_and_from_google_shows_once() {
        let own = [
            made(1, 50, "Renamed since", false),
            made(2, 40, "Standup", false),
            made(3, 30, "From a link only", false),
            made(9, 20, "Standup", true),
        ];
        let google = [
            made(1, 50, "New name", false),
            made(7, 40, "Standup", false),
            made(8, 20, "Standup", false),
        ];
        let ids: Vec<_> = merge(&own, &google).iter().map(|e| e.id).collect();
        assert_eq!(ids, [9, 8, 3, 7, 1], "reminders are never a twin");
    }
    #[test]
    fn google_is_read_every_15_minutes_and_on_opening_only() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let next = at(900);
        assert!(!due(at(899), next, false, Some(start)));
        assert!(due(at(900), next, false, Some(start)));
        assert!(!due(at(59), next, true, Some(start)), "just looked");
        assert!(due(at(60), next, true, Some(start)));
        // Put off before (a game, a metered line): opening the panel tries again.
        assert!(due(at(1), next, true, None));
        assert!(may_read(false, false, false));
        for i in 0..3 {
            assert!(!may_read(i == 0, i == 1, i == 2));
        }
    }
    #[test]
    fn a_missed_look_is_tried_again_in_a_minute_then_slower() {
        let secs: Vec<_> = (0..8).map(|n| wait_after(n).as_secs()).collect();
        assert_eq!(secs, [900, 60, 120, 240, 480, 900, 900, 900]);
    }
    #[test]
    fn the_switch_is_on_until_turned_off_and_then_shows_nothing() {
        assert!(switched_on("") && switched_on("google_calendar=1"));
        assert!(!switched_on("google_calendar=0"));
        let (r, _asked) = fresh();
        r.set(|s| (s.items, s.looked) = (Arc::new(vec![made(1, 10, "Standup", false)]), true));
        off(&r);
        let s = r.shared();
        assert!(s.items.is_empty() && !s.looked && s.trouble.is_none());
    }
    #[test]
    fn no_sign_in_says_so_and_asks_nobody() {
        let (r, _asked) = fresh();
        let mut client = api::Client::default();
        let mut web = |_: &api::Ask| -> api::Answer { panic!("no sign-in, no call") };
        read(&r, &mut client, None, true, &mut web);
        let s = r.shared();
        assert_eq!(
            s.trouble.map(Trouble::line),
            Some("Sign in from V1 Glass first")
        );
        drop(s);
        // Signed in since, but this is a game or a metered line: known, still not asked.
        read(&r, &mut client, Some(signed("r")), false, &mut web);
        assert!(r.shared().trouble.is_none() && r.shared().looked);
    }
    #[test]
    fn a_lost_connection_keeps_what_was_read() {
        let (r, _asked) = fresh();
        let mut client = api::Client::default();
        r.set(|s| s.items = Arc::new(vec![made(1, 10, "Standup", false)]));
        read(&r, &mut client, Some(signed("r")), true, &mut |_| None);
        assert_eq!(r.shared().items.len(), 1);
        assert_eq!(r.shared().trouble, Some(Trouble::NoAnswer));
    }
    /// From the field to Google and back into the list.
    #[test]
    fn a_typed_event_is_added_once_and_the_field_empties() {
        let (r, asked) = fresh();
        *SHARED.lock().expect("shared") = Arc::downgrade(&r);
        let mut d = Draft::default();
        assert_eq!(d.line(DAY).0, "e.g. lunch fri 1pm");
        d.key(13, DAY);
        assert!(d.line(DAY).1, "nothing to add");
        for c in "tea 2026-12-26 3pmx".encode_utf16().chain([8, 7]) {
            d.key(c, DAY);
        }
        assert_eq!(d.text(), "tea 2026-12-26 3pm");
        assert_eq!(
            d.line(DAY),
            (
                "Tea \u{b7} Sat 26 Dec \u{b7} 15:00 \u{2013} 16:00".into(),
                false
            )
        );
        d.key(13, DAY);
        d.key(13, DAY);
        d.key(u16::from(b'z'), DAY);
        assert_eq!(d.text(), "tea 2026-12-26 3pm", "held while it is sent");
        let sent: Vec<_> = asked.try_iter().collect();
        let [Ask::Add(plan)] = &sent[..] else {
            panic!("one event")
        };
        let mut client = api::Client::default();
        let mut web = |ask: &api::Ask| -> api::Answer {
            let token = r#"{"access_token":"t","expires_in":3599}"#.to_owned();
            Some((
                200,
                ask.bearer
                    .as_ref()
                    .map_or(token, |_| ask.body.clone().expect("body")),
            ))
        };
        d.settle();
        assert!(!d.text().is_empty());
        add(&r, &mut client, Some(signed("r")), plan, &mut web);
        d.settle();
        assert_eq!(d.text(), "");
        assert_eq!(d.line(DAY).0, "Added to Google Calendar");
        assert_eq!(r.shared().items[0].title, "Tea");
        // No answer: it says to look first, and keeps nothing it does not know.
        add(&r, &mut client, Some(signed("other")), plan, &mut |_| None);
        assert!(d.line(DAY).1 && r.shared().items.len() == 1);
    }
}
