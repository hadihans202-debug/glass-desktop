//! FRIDAY's island state. Phases, short words, her short reply, result
//! titles and the ask preview reach the bar: no audio, full prompts or
//! provider data, and none of it is logged. Every event names its session, so
//! a late reply cannot bring back an island the user already dismissed.

/// What FRIDAY is doing now, in island order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Listening,
    Thinking,
    Speaking,
    Answer,
    Ask,
    Down,
    /// A short line outside any session (Deck keeps it, for 8 s).
    Hint,
}
pub use glass_sys::friday_link::{Command, Event, PREVIEW, REPLY, RESULTS, Reason};
/// Live words kept for the island, in characters: about what fits in it.
const WORDS: usize = 32;
#[derive(Clone, Debug, PartialEq)]
pub struct Friday {
    pub phase: Phase,
    pub session: u64,
    pub words: String,
    pub results: u8,
    pub reason: Option<Reason>,
    /// Her answer text for the card.
    pub reply: String,
    /// Result rows by index: (index, title, source), sorted, at most 8.
    pub found: Vec<(u8, String, String)>,
    /// What an Ask would send: kind and preview text.
    pub ask: Option<(String, String)>,
    /// None means this request cannot persist a decision.
    pub remember: Option<bool>,
    /// The answer card is open (the user clicked her island in Answer).
    pub open: bool,
    /// The voice level of an assistant at the public door (None: her own link, which sends none).
    pub level: Option<f32>,
    /// That assistant's own words for Thinking, Ask and Down; empty: ours.
    pub line: String,
}
/// Sessions of the public door carry this bit: a click on one goes back through the door.
const DOOR: u64 = 1 << 63;
/// The door's own number of session `id`, if it is one of the door's.
pub(crate) fn door_session(id: u64) -> Option<u64> {
    (id & DOOR != 0).then_some(id & !DOOR)
}
/// The word the door's assistant gets for `c`; None: not its session.
pub(crate) fn door_word(c: &Command) -> Option<&'static str> {
    let (id, word) = match c {
        Command::Cancel(id) => (id, "cancel"),
        Command::Send(id) => (id, "send"),
        Command::Local(id) => (id, "local"),
        Command::Edit(id) => (id, "edit"),
        _ => return None,
    };
    (id & DOOR != 0).then_some(word)
}
impl Friday {
    fn new(phase: Phase, session: u64, reason: Option<Reason>) -> Self {
        Self {
            phase,
            session,
            words: String::new(),
            results: 0,
            reason,
            reply: String::new(),
            found: Vec::new(),
            ask: None,
            remember: None,
            open: false,
            level: None,
            line: String::new(),
        }
    }
    /// What the door's assistant shows now. A session of her own link is left alone. Returns
    /// whether the island must redraw (a new level alone only moves the bars).
    pub fn said(state: &mut Option<Self>, said: glass_sys::rings_door::Said) -> bool {
        use glass_sys::rings_door::State;
        if state.as_ref().is_some_and(|f| f.session & DOOR == 0) {
            return false;
        }
        let next = said.and_then(|(id, say)| {
            let phase = match say.state {
                State::Idle => return None,
                State::Listening => Phase::Listening,
                State::Thinking => Phase::Thinking,
                State::Speaking => Phase::Speaking,
                State::Answer => Phase::Answer,
                State::Ask => Phase::Ask,
                State::Down => Phase::Down,
            };
            let mut f = Self::new(phase, id | DOOR, None);
            f.level = Some(say.level);
            match phase {
                Phase::Listening => f.words = tail(&say.words),
                Phase::Speaking | Phase::Answer => f.reply = say.words,
                Phase::Ask => {
                    f.ask = Some((String::new(), say.words.clone()));
                    f.line = say.words;
                }
                _ => f.line = say.words,
            }
            f.open = phase == Phase::Answer
                && state
                    .as_ref()
                    .is_some_and(|s| s.session == f.session && s.open);
            Some(f)
        });
        let was = state.take().map(|mut f| {
            f.level = next.as_ref().and_then(|n| n.level);
            f
        });
        let changed = was != next;
        *state = next;
        changed
    }
    /// Apply one event. Returns whether the island changed.
    pub fn apply(state: &mut Option<Self>, event: Event) -> bool {
        let same = |id: u64| state.as_ref().is_some_and(|f| f.session == id);
        let down = state.as_ref().is_some_and(|f| f.phase == Phase::Down);
        let next = match event {
            Event::Woke(id) if !same(id) || down => Some(Self::new(Phase::Listening, id, None)),
            Event::Cancel(id) | Event::Done(id) if same(id) => None,
            // The FRIDAY process went away: nothing is listening any more.
            Event::Gone if state.is_some() => None,
            // Only a session can fail: the next wake or press shows the reason.
            Event::Down(reason) if state.is_some() => Some(Self::new(
                Phase::Down,
                state.as_ref().map_or(0, |f| f.session),
                Some(reason),
            )),
            Event::Heard(id, words) if same(id) => state.clone().map(|mut f| {
                f.words = tail(&words);
                f.phase = Phase::Listening;
                f
            }),
            Event::Thinking(id) if same(id) => state.clone().map(|f| Self {
                phase: Phase::Thinking,
                ..f
            }),
            Event::Speaking(id) if same(id) => state.clone().map(|f| Self {
                phase: Phase::Speaking,
                ..f
            }),
            Event::Ask(id) if same(id) => state.clone().map(|f| Self {
                phase: Phase::Ask,
                ..f
            }),
            Event::Answer(id, n) if same(id) => state.clone().map(|f| Self {
                phase: Phase::Answer,
                results: n,
                ..f
            }),
            Event::Reply(id, text) if same(id) => state.clone().map(|f| Self {
                reply: text.chars().take(REPLY).collect(),
                ..f
            }),
            Event::Result(id, i, title, source) if same(id) && i < RESULTS => {
                state.clone().map(|mut f| {
                    match f.found.binary_search_by_key(&i, |r| r.0) {
                        Ok(at) => f.found[at] = (i, title, source),
                        Err(at) => f.found.insert(at, (i, title, source)),
                    }
                    f
                })
            }
            Event::Preview(id, kind, text) if same(id) => state.clone().map(|f| Self {
                ask: Some((kind, text.chars().take(PREVIEW).collect())),
                remember: None,
                ..f
            }),
            Event::MayRemember(id)
                if same(id) && state.as_ref().is_some_and(|f| f.ask.is_some()) =>
            {
                state.clone().map(|mut f| {
                    f.remember.get_or_insert(false);
                    f
                })
            }
            // Stale: another session's late reply, or one after a dismissal.
            _ => return false,
        };
        let changed = *state != next;
        *state = next;
        changed
    }
    /// A door question the pill would cut: it is asked in the card, in full, beside a Send
    /// button that could otherwise send words nobody could read.
    pub(crate) fn wordy_ask(&self) -> bool {
        self.phase == Phase::Ask && self.session & DOOR != 0 && self.line.chars().count() > 22
    }
    /// Island text for this phase.
    pub fn label(&self) -> String {
        if self.line.is_empty() {
            self.plain()
        } else {
            self.line.clone()
        }
    }
    /// The same without an assistant's own line.
    pub(crate) fn plain(&self) -> String {
        match self.phase {
            Phase::Listening if !self.words.is_empty() => self.words.clone(),
            Phase::Listening => "Listening…".into(),
            Phase::Thinking => "Thinking…".into(),
            Phase::Speaking => "Speaking…".into(),
            Phase::Answer => match self.results {
                0 => "Done".into(),
                1 => "Found 1".into(),
                n => format!("Found {n}"),
            },
            Phase::Ask => "Send to cloud?".into(),
            Phase::Down => self.reason.map_or("Unavailable", Reason::words).into(),
            Phase::Hint => self.words.clone(),
        }
    }
}
/// The end of what was said: the newest words matter most.
fn tail(words: &str) -> String {
    let words = words.replace(['\n', '\r'], " ");
    let n = words.chars().count();
    if n > WORDS {
        std::iter::once('…')
            .chain(words.chars().skip(n + 1 - WORDS))
            .collect()
    } else {
        words
    }
}
pub(crate) const SEND: u32 = 40;
pub(crate) const KEEP: u32 = 66;
/// Island width beyond the ring and words, matching activity_draw.
pub(crate) fn extra(phase: Phase, look: &crate::activities::FridayLook) -> u32 {
    match phase {
        Phase::Listening if look.listen_bars => 29,
        Phase::Speaking if look.speak_wave => 32,
        Phase::Speaking => 24,
        Phase::Ask if !look.ask_card => SEND + KEEP + 10,
        Phase::Answer => 14,
        _ => 0,
    }
}
/// Preview fixture by name: friday, friday_think, friday_speak, friday_answer,
/// friday_ask, friday_down.
pub fn fixture(name: &str) -> Option<Friday> {
    let mut f = None;
    Friday::apply(&mut f, Event::Woke(1));
    let event = match name {
        "friday" => Event::Heard(1, "open spotify and play focus".into()),
        "friday_think" => Event::Thinking(1),
        "friday_speak" => Event::Speaking(1),
        "friday_answer" => {
            Friday::apply(
                &mut f,
                Event::Reply(
                    1,
                    "Here are three focus playlists. The first is instrumental and runs \
                     for about two hours, which suits a long coding session; the other \
                     two are shorter and have some vocals."
                        .into(),
                ),
            );
            for (i, title, source) in [
                (0, "Deep Focus · 2 h instrumental", "Spotify"),
                (
                    1,
                    "Lo-fi beats to code and relax to, extended mix",
                    "YouTube",
                ),
                (2, "Brain Food", "spotify.com"),
            ] {
                Friday::apply(&mut f, Event::Result(1, i, title.into(), source.into()));
            }
            Event::Answer(1, 3)
        }
        "friday_ask" => {
            Friday::apply(
                &mut f,
                Event::Preview(
                    1,
                    "web search".into(),
                    "focus music for a two hour coding session without vocals".into(),
                ),
            );
            Event::Ask(1)
        }
        "friday_down" => Event::Down(Reason::MicBlocked),
        _ => return None,
    };
    Friday::apply(&mut f, event);
    f
}

#[test]
fn remember_needs_current_preview_and_resets_for_each_request() {
    let mut state = None;
    Friday::apply(&mut state, Event::Woke(9));
    assert!(!Friday::apply(&mut state, Event::MayRemember(9)));
    Friday::apply(&mut state, Event::Preview(9, String::new(), String::new()));
    assert!(!Friday::apply(&mut state, Event::MayRemember(8)));
    assert!(Friday::apply(&mut state, Event::MayRemember(9)));
    let f = state.as_mut().expect("current session");
    assert_eq!(f.remember, Some(false));
    f.remember = Some(true);
    Friday::apply(&mut state, Event::Preview(9, String::new(), String::new()));
    assert_eq!(state.as_ref().expect("current session").remember, None);
}
#[test]
fn sessions_cancel_and_late_replies() {
    let mut f = None;
    assert!(!Friday::apply(&mut f, Event::Thinking(1)), "no session yet");
    assert!(Friday::apply(&mut f, Event::Woke(1)));
    assert_eq!(f.as_ref().map(Friday::label).as_deref(), Some("Listening…"));
    Friday::apply(&mut f, Event::Heard(1, "x".repeat(200) + "\nend"));
    let words = f.as_ref().map(|f| f.words.clone()).unwrap_or_default();
    assert_eq!(words.chars().count(), WORDS);
    assert!(
        words.starts_with('…') && words.ends_with("x end"),
        "{words}"
    );
    assert!(
        !Friday::apply(&mut f, Event::Speaking(2)),
        "other session ignored"
    );
    Friday::apply(&mut f, Event::Answer(1, 3));
    assert_eq!(f.as_ref().map(Friday::label).as_deref(), Some("Found 3"));
    assert!(
        !Friday::apply(&mut f, Event::Cancel(9)),
        "another session's cancel"
    );
    assert!(Friday::apply(&mut f, Event::Cancel(1)));
    assert!(f.is_none());
    assert!(
        !Friday::apply(&mut f, Event::Down(Reason::NoModel)),
        "no session to fail"
    );
    // A reply that arrives after the user dismissed the island stays hidden.
    assert!(!Friday::apply(&mut f, Event::Answer(1, 2)));
    assert!(!Friday::apply(&mut f, Event::Done(1)));
    assert!(f.is_none());
    // Done ends only its own session.
    Friday::apply(&mut f, Event::Woke(3));
    assert!(!Friday::apply(&mut f, Event::Done(2)));
    assert!(Friday::apply(&mut f, Event::Done(3)));
    // Woke for the running session is not a restart.
    Friday::apply(&mut f, Event::Woke(4));
    Friday::apply(&mut f, Event::Thinking(4));
    assert!(!Friday::apply(&mut f, Event::Woke(4)));
    assert_eq!(f.as_ref().map(|f| f.phase), Some(Phase::Thinking));
    Friday::apply(&mut f, Event::Down(Reason::Offline));
    assert_eq!(f.as_ref().map(Friday::label).as_deref(), Some("Offline"));
    // The next wake after a failure starts fresh, even with the same id.
    assert!(Friday::apply(&mut f, Event::Woke(4)));
    assert_eq!(f.as_ref().map(|f| f.phase), Some(Phase::Listening));
    // FRIDAY's process going away clears her island; nothing else happens.
    assert!(Friday::apply(&mut f, Event::Gone));
    assert!(f.is_none() && !Friday::apply(&mut f, Event::Gone));
    for name in [
        "friday",
        "friday_think",
        "friday_speak",
        "friday_answer",
        "friday_ask",
        "friday_down",
    ] {
        assert!(fixture(name).is_some(), "{name}");
    }
}
#[test]
fn replies_results_and_preview_stay_with_their_session() {
    let mut f = None;
    assert!(
        !Friday::apply(&mut f, Event::Reply(1, "early".into())),
        "no session"
    );
    Friday::apply(&mut f, Event::Woke(1));
    assert!(Friday::apply(&mut f, Event::Reply(1, "x".repeat(900))));
    assert!(!Friday::apply(&mut f, Event::Reply(2, "other".into())));
    // Rows keep their index order and a resent index replaces its row.
    for (i, t) in [(2, "c"), (0, "a"), (7, "h"), (0, "A")] {
        Friday::apply(&mut f, Event::Result(1, i, t.into(), "web".into()));
    }
    assert!(!Friday::apply(
        &mut f,
        Event::Result(1, 8, "i".into(), "web".into())
    ));
    assert!(!Friday::apply(
        &mut f,
        Event::Result(9, 1, "late".into(), "web".into())
    ));
    assert!(Friday::apply(
        &mut f,
        Event::Preview(1, "web search".into(), "y".repeat(900))
    ));
    assert!(!Friday::apply(
        &mut f,
        Event::Preview(3, "k".into(), "late".into())
    ));
    let s = f
        .clone()
        .unwrap_or_else(|| Friday::new(Phase::Down, 0, None));
    assert_eq!(s.reply.chars().count(), REPLY);
    let rows: Vec<_> = s.found.iter().map(|r| (r.0, r.1.as_str())).collect();
    assert_eq!(rows, [(0, "A"), (2, "c"), (7, "h")]);
    assert_eq!(s.ask.map(|a| a.1.chars().count()), Some(PREVIEW));
    // A new session starts empty; a cancelled one ignores late text.
    Friday::apply(&mut f, Event::Woke(2));
    let fresh = f
        .as_ref()
        .is_some_and(|f| f.reply.is_empty() && f.found.is_empty() && f.ask.is_none());
    assert!(fresh);
    Friday::apply(&mut f, Event::Cancel(2));
    assert!(!Friday::apply(&mut f, Event::Reply(2, "late".into())));
    assert!(f.is_none());
}
