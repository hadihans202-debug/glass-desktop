//! The hidden fixture of the assistant door: an assistant that goes through every state, played
//! on a bar off the screen. `GLASS_PICTURES=<dir>` keeps a picture of each state.
use crate::activities::{Deck, Kind};
use crate::animations::{Effects, resolve};
use crate::friday::{Command, Phase, door_word};
use crate::*;
use glass_sys::rings_door::{Said, Say, State};
use glass_ui::{Node, Preset, Ui, diagnostics::Observer};
use std::time::{Duration, Instant};

#[path = "helper_tour.rs"]
mod helper_tour;

/// Every state in the order of a conversation, with its words.
const TOUR: [(State, &str); 7] = [
    (State::Listening, "find a quiet playlist"),
    (State::Thinking, ""),
    (State::Speaking, "Here is one of two hours."),
    (State::Answer, "Here is one of two hours, without vocals."),
    (State::Ask, "Send this to the web search?"),
    (State::Down, "I can't do that one"),
    (State::Idle, ""),
];
fn said(id: u64, state: State, level: f32, words: &str) -> Said {
    let words = words.into();
    (state != State::Idle).then_some((
        id,
        Say {
            state,
            level,
            words,
        },
    ))
}
fn settings(values: &[(&str, &str)]) -> Settings {
    let mut s = Settings::default();
    for (k, v) in [("anim_follow_windows", "0")].iter().chain(values) {
        s.options.insert(k.to_string(), v.to_string());
    }
    s.live = config::settings(s.options.clone()).live;
    s
}
fn data() -> Data {
    let mut d = Data::fixture(false);
    (d.on_battery, d.ac, d.charging) = (false, true, false);
    d
}

/// A bar off the screen that the assistant drives as the shell does.
struct Bar<'a> {
    ui: &'a Ui,
    s: Settings,
    d: Data,
    h: Interaction,
    p: Placement,
    host: glass_ui::Host<'a>,
    fx: Effects,
    seen: Observer,
}
impl<'a> Bar<'a> {
    fn new(ui: &'a Ui, s: Settings) -> Result<Self> {
        let (d, h) = (data(), Interaction::default());
        let (p, node) = draw::render(ui, 1440, &s, &d, Time::SAMPLE, &h, 0)?;
        let mut host = ui.host(glass_ui::Kind::Bar, &node, 200, false)?;
        let mut fx = Effects::default();
        fx.apply(&mut host, None, &p, &s, &d, &h)?;
        let seen = Observer::proof(&host)?;
        Ok(Self {
            ui,
            s,
            d,
            h,
            p,
            host,
            fx,
            seen,
        })
    }
    fn say(&mut self, said: Said) -> Result<bool> {
        let level = said.as_ref().map(|s| s.1.level);
        let changed = self.h.activities.assistant(said, 0);
        if changed {
            self.redraw()?
        }
        if let Some(level) = level {
            self.fx.hear(&self.host, &self.s, &self.d, level)?
        }
        Ok(changed)
    }
    fn redraw(&mut self) -> Result<()> {
        let (s, d) = (&self.s, &self.d);
        let (p, node): (Placement, Node) =
            draw::render(self.ui, 1440, s, d, Time::SAMPLE, &self.h, 0)?;
        self.host
            .animate_tree(node, resolve(s, d, Preset::Default, "island"))?;
        self.fx
            .apply(&mut self.host, Some(&self.p), &p, s, d, &self.h)?;
        self.h.glow = p.glow;
        self.p = p;
        Ok(())
    }
    /// The frames of `ms`: when each came and the pixels of the bar's `[left, right)` (DIP).
    fn frames(&mut self, ms: u64, [l, r]: [u32; 2], name: &str) -> Result<Vec<(u128, Vec<u8>)>> {
        let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
        let (mut out, start) = (Vec::new(), Instant::now());
        while start.elapsed() < Duration::from_millis(ms) {
            glass_ui::Input::pump(&mut [])?;
            glass_ui::Input::wait(&self.host, Duration::from_millis(2))?;
            let at = start.elapsed().as_millis();
            let file = dir
                .as_ref()
                .filter(|_| !name.is_empty())
                .map(|d| d.join(format!("{name}-{at:04}.png")));
            let height = self.p.height;
            self.seen.inspect_fixture(file.as_deref(), |w, _, px| {
                let row = |y: u32| {
                    let from = ((y * w + 2 * l) * 4) as usize;
                    &px[from..from + 8 * (r - l) as usize]
                };
                out.push((at, (0..2 * height).flat_map(row).copied().collect()));
            })?;
        }
        Ok(out)
    }
    /// Pixels that differ clearly, summed over the frames.
    fn moves(frames: &[(u128, Vec<u8>)]) -> usize {
        let far = |a: &[u8], b: &[u8]| {
            let pairs = a.iter().zip(b);
            pairs.filter(|(a, b)| a.abs_diff(**b) > 16).count() > 8
        };
        frames.windows(2).filter(|w| far(&w[0].1, &w[1].1)).count()
    }
    fn ring(&self) -> [u32; 2] {
        [self.p.music.x, self.p.music.x + 34]
    }
    fn island(&self) -> [u32; 2] {
        [self.p.music.x, self.p.music.end()]
    }
}

#[test]
fn the_assistant_plays_every_state_on_the_island() -> Result<()> {
    let ui = Ui::new_proof()?;
    let mut bar = Bar::new(&ui, settings(&[]))?;
    bar.frames(400, [0, 40], "")?;
    let quiet = bar.frames(400, [0, 1440], "")?.len();
    assert_eq!(quiet, 0, "nobody there: nothing runs");
    for (i, (state, words)) in TOUR.into_iter().enumerate() {
        bar.say(said(1, state, 0.5, words))?;
        let front = bar.p.items.first().and_then(|i| i.friday);
        let name = format!("{i}-{state:?}");
        let (ring, island) = (bar.ring(), bar.island());
        bar.frames(1600, island, &name)?;
        let run = bar.frames(500, if front.is_some() { ring } else { [0, 1440] }, "")?;
        let moved = Bar::moves(&run);
        println!("{name}: {} frames, the ring moved in {moved}", run.len());
        match state {
            State::Listening | State::Thinking | State::Speaking => {
                assert!(moved >= 20, "{name}: {moved} of {} frames", run.len());
                for ring in draw::GYRO {
                    bar.host.layer(draw::island_base() + ring)?;
                }
            }
            _ => assert_eq!(moved, 0, "{name} must rest"),
        }
        assert_eq!(front.is_some(), state != State::Idle, "{name}");
        if state == State::Down {
            let item = &bar.p.items[0];
            assert_eq!(
                (item.label.as_str(), item.friday),
                (words, Some(Phase::Down))
            );
        }
    }
    // Gone: the bar is as before, and nothing is left running on it.
    assert!(bar.p.items.iter().all(|i| i.kind != Kind::Friday));
    assert!(bar.frames(400, [0, 1440], "")?.is_empty());
    Ok(())
}
/// The bars stand as high as the voice, move only when it does, and need no redraw.
#[test]
fn the_voice_level_moves_the_bars_and_only_them() -> Result<()> {
    let ui = Ui::new_proof()?;
    for state in [State::Listening, State::Speaking] {
        let mut bar = Bar::new(&ui, settings(&[("anim_friday_rings", "0")]))?;
        bar.say(said(1, state, 0., "hello"))?;
        // (Beside the ring, which pulses while she listens.)
        let area = [bar.p.music.x + 35, bar.p.music.x + 62];
        let low = bar.frames(1500, area, "")?.pop().ok_or("no frame")?.1;
        let far = |a: &[u8], b: &[u8]| {
            let pairs = a.iter().zip(b);
            pairs.filter(|(a, b)| a.abs_diff(**b) > 40).count()
        };
        // A level travels out from the middle: more bars stand with each one.
        let (mut stood, mut high) = (0, Vec::new());
        for step in 0..3 {
            assert!(!bar.say(said(1, state, 1., "hello"))?, "no redraw");
            let run = bar.frames(300, area, "")?;
            assert!(Bar::moves(&run) >= 2, "{state:?} {step}: it eases");
            high = run.last().ok_or("no frame")?.1.clone();
            let ink = far(&high, &low);
            assert!(ink > stood + 20, "{state:?} {step}: {ink} after {stood}");
            stood = ink;
        }
        // The same voice again: the bars stay up and still.
        bar.say(said(1, state, 1., "hello"))?;
        bar.frames(200, area, "")?;
        let still = bar.frames(300, area, "")?;
        assert_eq!(Bar::moves(&still), 0, "{state:?} at rest");
        assert!(still.iter().all(|f| far(&f.1, &high) < stood));
        for _ in 0..4 {
            bar.say(said(1, state, 0., "hello"))?;
        }
        let end = bar.frames(400, area, "")?.pop().ok_or("no frame")?.1;
        assert!(far(&end, &low) < 20, "{state:?}: silence lowers them");
    }
    Ok(())
}
#[test]
fn reduce_motion_and_the_switch_leave_the_rings_still() -> Result<()> {
    let ui = Ui::new_proof()?;
    for (key, rings) in [("anim_reduce", true), ("anim_friday_rings", false)] {
        let mut s = settings(&[("anim_friday_listen", "0")]);
        if key == "anim_reduce" {
            s.reduce = true
        } else {
            s = settings(&[(key, "0"), ("anim_friday_listen", "0")])
        }
        let mut bar = Bar::new(&ui, s)?;
        bar.say(said(1, State::Listening, 0.5, "hello"))?;
        bar.frames(1500, [0, 40], "")?;
        let run = bar.frames(400, bar.ring(), "")?;
        assert!(run.is_empty(), "{key}: {} frames", run.len());
        let base = draw::island_base();
        assert_eq!(bar.host.layer(base + draw::GYRO[0]).is_ok(), rings, "{key}");
        assert_eq!(bar.host.layer(base + 1).is_ok(), !rings, "{key}");
    }
    Ok(())
}
#[test]
fn the_deck_follows_the_door_and_the_owner() {
    let mut deck = Deck::default();
    let label = |deck: &Deck, d: &Data| {
        let items = deck.ordered(&Default::default(), d, 0);
        items.first().map(|i| i.label.clone())
    };
    assert!(!deck.assistant(None, 0), "nobody there, nothing new");
    assert!(deck.assistant(said(1, State::Ask, 0.2, "Send it?"), 0));
    assert!(
        !deck.assistant(said(1, State::Ask, 0.9, "Send it?"), 0),
        "a level is no redraw"
    );
    let d = data();
    assert_eq!(label(&deck, &d).as_deref(), Some("Send it?"));
    // Others see the screen: only that something is asked.
    let shared = Data {
        presenting: true,
        ..d.clone()
    };
    assert!(label(&deck, &shared).is_some_and(|l| l != "Send it?"));
    let id = deck.friday_now().map(|f| f.session).unwrap_or_default();
    for (c, word) in [
        (Command::Send(id), "send"),
        (Command::Local(id), "local"),
        (Command::Edit(id), "edit"),
        (Command::Cancel(id), "cancel"),
    ] {
        assert_eq!(door_word(&c), Some(word));
    }
    // Her own link's sessions never go to the door.
    assert_eq!(door_word(&Command::Send(1)), None);
    // Dismissed: this conversation stays away, the next one shows.
    assert_eq!(deck.friday_tap(), Some(Command::Cancel(id)));
    assert!(!deck.assistant(said(1, State::Speaking, 0., "still here"), 0));
    assert!(deck.friday_now().is_none());
    assert!(deck.assistant(said(2, State::Listening, 0., ""), 0));
    // It went away.
    assert!(deck.assistant(None, 0) && deck.friday_now().is_none());
    // While FRIDAY's own session is up the door shows nothing and clears nothing.
    let mut deck = Deck::preview("friday", 0);
    assert!(!deck.assistant(said(3, State::Answer, 0., "mine"), 0));
    assert!(!deck.assistant(None, 0) && deck.friday_now().is_some());
}
