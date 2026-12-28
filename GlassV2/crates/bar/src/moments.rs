//! Island moments: what comes onto the island moves in its own way, once. Each is a short play of
//! the symbol already drawn there (compositor keyframes and one spring), no new layer or picture.
use crate::activities::{Item, Kind};
use crate::*;
use glass_ui::{Host, Motion, Preset};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Moment {
    /// The charger's bolt drops into the pill.
    Bolt,
    /// A finished transfer's tick, or "Saved", hops.
    Tick,
    /// The page falls into the bin (`Effects::moment` plays it).
    Drop,
    /// The plug is pulled out to the side.
    Unplug,
    /// Charging: the battery's bars fill one after another.
    Fill,
    /// The battery reached its limit: it fills up to the brim.
    Full,
    /// Low battery (true: 10 % or less): it sags under its own weight.
    Sag(bool),
    /// A timer starts: the clock and its ring are wound up.
    Wind,
    /// A timer is done, or a meeting is now: the symbol swings like a bell.
    Ring,
    /// A stopwatch starts: its hand runs one quick round.
    Lap,
    /// Focus on: the moon rises.
    Moonrise,
    /// Focus off: the moon goes down.
    Moonset,
    /// A meeting soon: the calendar's page folds down.
    Page,
    /// A call: the voice bars stand up one after another.
    Voices,
    /// A download starts: the arrow falls and lands.
    Land,
    /// A copy starts: the sheet slides off the pile.
    Sheet,
    /// Earbuds: the two halves snap together.
    Snap,
    /// A Bluetooth device joins from the side.
    Join,
    /// VPN and Fn lock: the lock swings shut.
    Lock,
    /// A hotspot: two beats, like a sender.
    Beat,
    /// Copied: a stamp comes down.
    Stamp,
    /// The shelf: the folder opens.
    Folder,
    /// A recording: the light comes on.
    Light,
    /// A game closed: the controller rumbles.
    Rumble,
    /// Put on the desktop: it is set down from the side.
    SetDown,
    /// Rain: the cloud puffs up.
    Cloud,
    /// No internet: the signal flickers out and comes back faint, then full.
    Flicker,
    /// Back online: the signal grows from its foot.
    Signal,
    /// The day's first unlock: the sun rises.
    Sunrise,
    /// A file tool starts: a quarter turn.
    Crank,
    /// A file tool failed: the sign sways on its foot.
    Sway,
    /// Microphone off: it closes like an eye. On: it stands up.
    Hush,
    Speak,
    /// Another mode: the dial turns to its place.
    Dial,
    /// Keyboard light: a key is pressed.
    Key,
    /// Touchpad: a finger's swipe.
    Swipe,
    /// Camera: the iris opens.
    Iris,
    /// Another graphics mode: the chip turns over.
    Chip,
    /// An AI helper needs the owner: its whole mark bounces once.
    Nudge,
    /// Headphones out: the music's bars fall flat, one after another.
    Flat,
}
use Moment::*;

/// Which parts of the pill play a moment.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Parts {
    Symbol,
    /// The symbol with its ring and track.
    Dial,
    /// The battery's five bars, or the call's four: each starts this many ms after the last.
    Row(f32),
    /// The whole drawn battery.
    Battery,
}
/// (property, [(ms, value)]): eased between the values, the last one is at rest.
type Track = (&'static str, &'static [(f32, f32)]);
#[derive(Clone, Copy, PartialEq, Debug)]
struct Act {
    parts: Parts,
    /// It springs in from here (DIP); all zero: it stays where it is.
    from: [f32; 2],
    spring: Preset,
    /// The point it turns and grows about, as fractions of the part.
    pivot: [f32; 2],
    tracks: &'static [Track],
}
const X: &str = "Scale.X";
const Y: &str = "Scale.Y";
const TURN: &str = "RotationAngle";
const REST: Act = Act {
    parts: Parts::Symbol,
    from: [0., 0.],
    spring: Preset::Bouncy,
    pivot: [0.5, 0.5],
    tracks: &[],
};
const FOOT: [f32; 2] = [0.5, 1.];
const TOP: [f32; 2] = [0.5, 0.];

impl Moment {
    /// What `item` is on the island; None: it has a motion of its own already (music, the
    /// laptop's side view, FRIDAY, the page in the bin) or is no event.
    pub(crate) fn of(item: &Item) -> Option<Self> {
        Some(match item.kind {
            Kind::Toast => return Self::toast(item),
            Kind::Timer if item.countdown == Some(0) => Ring,
            Kind::Timer => Wind,
            Kind::Stopwatch => Lap,
            Kind::Charging => Fill,
            Kind::Battery => Sag(item.progress.is_some_and(|p| p <= 0.1)),
            Kind::Focus if item.label == "Focus off" => Moonset,
            Kind::Focus => Moonrise,
            Kind::Calendar if item.progress == Some(0.) => Ring,
            Kind::Calendar => Page,
            Kind::Call => Voices,
            // (Finished ones are the tick's: `Effects::apply` plays it with their ring.)
            Kind::Download | Kind::Copy | Kind::Job
                if item.progress.is_some_and(|p| p >= 0.999) =>
            {
                return None;
            }
            Kind::Download => Land,
            Kind::Copy => Sheet,
            Kind::Job if item.glyph == '\u{e7ba}' => Sway,
            Kind::Job => Crank,
            Kind::Earbuds => Snap,
            Kind::Bluetooth => Join,
            Kind::Vpn => Lock,
            Kind::Hotspot => Beat,
            Kind::Copied => Stamp,
            Kind::Shelf => Folder,
            Kind::Recording if item.glyph == '\u{e73e}' => Tick,
            Kind::Recording => Light,
            Kind::Game => Rumble,
            Kind::Undo if draw::trashed(item) => return None,
            Kind::Undo => SetDown,
            Kind::Rain => Cloud,
            Kind::Unplugged => Flat,
            // (At work its ring turns: `Effects::helper`.)
            Kind::Ai => match item.glyph {
                '\u{e8c9}' => Nudge,
                '\u{e73e}' => Tick,
                _ => return None,
            },
            Kind::Closing if item.progress.is_some() => Dial,
            Kind::Closing => Sway,
            Kind::Notice => match item.glyph {
                '\u{eb5e}' => Flicker,
                '\u{e701}' => Signal,
                '\u{e73e}' => Tick,
                _ => Sunrise,
            },
            Kind::Music | Kind::Port | Kind::Friday | Kind::Speak | Kind::Idle => return None,
        })
    }
    fn toast(item: &Item) -> Option<Self> {
        Some(match item.glyph {
            '\u{e945}' if item.label.starts_with("Plugged in") => Bolt,
            '\u{e945}' => Unplug,
            '\u{e74f}' => Hush,
            '\u{e720}' => Speak,
            '\u{e7e8}' => Dial,
            '\u{e765}' => Key,
            '\u{efa5}' => Swipe,
            '\u{e722}' => Iris,
            '\u{e72e}' => Lock,
            '\u{e7f4}' => Chip,
            '\u{e83f}' => Full,
            _ => return None,
        })
    }
    /// The moment of the toast in `new` if it just came: another event, or the same key again
    /// (the charger's percentage only ticks).
    pub(crate) fn of_toast(old: Option<&Item>, new: &Item) -> Option<Self> {
        let now = Self::of(new)?;
        let again = matches!(now, Bolt | Unplug);
        old.is_none_or(|o| Self::of(o) != Some(now) || o.label != new.label && !again)
            .then_some(now)
    }
    /// The moment of `item` if it just came onto the island, from what was there (`old`, in
    /// front or beside): a new arrival, or one that became another moment (a timer that is
    /// done). A pill that only comes to the front again plays nothing.
    pub(crate) fn arrival(old: &[Item], item: &Item) -> Option<Self> {
        let now = Self::of(item)?;
        let was = old.iter().find(|o| o.kind == item.kind);
        // These words name the event: another device or another copy is news on the same pill.
        let named = matches!(item.kind, Kind::Bluetooth | Kind::Copied);
        was.is_none_or(|o| Self::of(o) != Some(now) || named && o.label != item.label)
            .then_some(now)
    }
    /// It only ever happens on battery, so the low-battery rule of the "alive" moments would
    /// always hide it.
    pub(crate) fn of_battery(self) -> bool {
        matches!(self, Unplug | Sag(_))
    }
    fn act(self) -> Act {
        match self {
            Bolt => Act {
                from: [0., -10.],
                ..REST
            },
            Tick => Act {
                from: [0., 6.],
                ..REST
            },
            Drop => REST,
            Unplug => Act {
                from: [-10., 0.],
                spring: Preset::Default,
                tracks: &[(TURN, &[(0., -0.6), (380., 0.)])],
                ..REST
            },
            Fill => Act {
                parts: Parts::Row(60.),
                pivot: FOOT,
                tracks: &[(Y, &[(0., 0.1), (180., 1.15), (270., 1.)])],
                ..REST
            },
            Full => Act {
                pivot: [0., 0.5],
                tracks: &[(X, &[(0., 0.2), (300., 1.12), (420., 1.)])],
                ..REST
            },
            Sag(_) => Act {
                parts: Parts::Battery,
                pivot: FOOT,
                tracks: &[
                    (Y, &[(0., 1.), (220., 0.6), (360., 1.08), (500., 1.)]),
                    (X, &[(0., 1.), (220., 1.12), (360., 0.98), (500., 1.)]),
                ],
                ..REST
            },
            Wind => Act {
                parts: Parts::Dial,
                tracks: &[(
                    TURN,
                    &[(0., -std::f32::consts::PI), (340., 0.2), (460., 0.)],
                )],
                ..REST
            },
            Ring => Act {
                pivot: TOP,
                tracks: &[(
                    TURN,
                    &[
                        (0., 0.),
                        (90., 0.5),
                        (210., -0.42),
                        (330., 0.3),
                        (450., -0.18),
                        (550., 0.08),
                        (640., 0.),
                    ],
                )],
                ..REST
            },
            Lap => Act {
                tracks: &[(TURN, &[(0., -std::f32::consts::TAU), (520., 0.)])],
                ..REST
            },
            Moonrise => Act {
                from: [-3., 10.],
                spring: Preset::Default,
                tracks: &[(TURN, &[(0., -0.7), (420., 0.)])],
                ..REST
            },
            Moonset => Act {
                from: [-3., -9.],
                spring: Preset::Default,
                tracks: &[(TURN, &[(0., 0.7), (420., 0.)])],
                ..REST
            },
            Page => Act {
                pivot: TOP,
                tracks: &[(Y, &[(0., 0.1), (220., 1.14), (360., 1.)])],
                ..REST
            },
            Voices => Act {
                parts: Parts::Row(55.),
                tracks: &[(Y, &[(0., 0.1), (150., 1.25), (270., 1.)])],
                ..REST
            },
            Land => Act {
                from: [0., -9.],
                spring: Preset::Snappy,
                pivot: FOOT,
                tracks: &[(Y, &[(0., 1.25), (150., 1.2), (230., 0.7), (360., 1.)])],
                ..REST
            },
            Sheet => Act {
                from: [-8., -6.],
                spring: Preset::Default,
                ..REST
            },
            Snap => Act {
                tracks: &[
                    (X, &[(0., 1.7), (170., 0.82), (300., 1.)]),
                    (Y, &[(0., 0.8), (170., 1.1), (300., 1.)]),
                ],
                ..REST
            },
            Join => Act {
                from: [12., 0.],
                ..REST
            },
            Lock => Act {
                pivot: [0.1, 1.],
                tracks: &[(TURN, &[(0., -0.75), (190., 0.14), (300., 0.)])],
                ..REST
            },
            Beat => Act {
                tracks: &[(X, BEAT), (Y, BEAT)],
                ..REST
            },
            Stamp => Act {
                tracks: &[(X, STAMP), (Y, STAMP)],
                ..REST
            },
            Folder => Act {
                pivot: FOOT,
                tracks: &[
                    (Y, &[(0., 0.45), (170., 1.16), (310., 1.)]),
                    (X, &[(0., 1.2), (170., 0.94), (310., 1.)]),
                ],
                ..REST
            },
            Light => Act {
                tracks: &[(X, LIGHT), (Y, LIGHT)],
                ..REST
            },
            Rumble => Act {
                tracks: &[(
                    TURN,
                    &[
                        (0., 0.),
                        (45., 0.22),
                        (100., -0.22),
                        (155., 0.18),
                        (210., -0.18),
                        (265., 0.1),
                        (330., 0.),
                    ],
                )],
                ..REST
            },
            SetDown => Act {
                from: [9., -7.],
                ..REST
            },
            Cloud => Act {
                pivot: FOOT,
                tracks: &[
                    (X, &[(0., 0.2), (230., 1.18), (360., 1.)]),
                    (Y, &[(0., 0.8), (230., 1.05), (360., 1.)]),
                ],
                ..REST
            },
            Flicker => Act {
                tracks: &[(
                    "Opacity",
                    &[
                        (0., 1.),
                        (70., 0.1),
                        (150., 0.9),
                        (230., 0.08),
                        (360., 0.6),
                        (440., 0.2),
                        (600., 1.),
                    ],
                )],
                ..REST
            },
            Signal => Act {
                pivot: FOOT,
                tracks: &[(X, SIGNAL), (Y, SIGNAL)],
                ..REST
            },
            Sunrise => Act {
                from: [0., 12.],
                spring: Preset::Default,
                tracks: &[(TURN, &[(0., -1.6), (620., 0.)])],
                ..REST
            },
            Crank => Act {
                tracks: &[(
                    TURN,
                    &[(0., -std::f32::consts::FRAC_PI_2), (240., 0.16), (360., 0.)],
                )],
                ..REST
            },
            Sway => Act {
                pivot: FOOT,
                tracks: &[(
                    TURN,
                    &[
                        (0., 0.),
                        (90., -0.35),
                        (210., 0.3),
                        (330., -0.15),
                        (440., 0.),
                    ],
                )],
                ..REST
            },
            Hush => Act {
                tracks: &[(Y, &[(0., 1.), (110., 0.12), (240., 1.08), (330., 1.)])],
                ..REST
            },
            Speak => Act {
                from: [0., 7.],
                pivot: FOOT,
                tracks: &[(Y, &[(0., 0.5), (180., 1.15), (300., 1.)])],
                ..REST
            },
            Dial => Act {
                tracks: &[(TURN, &[(0., -1.9), (260., 0.3), (400., 0.)])],
                ..REST
            },
            Key => Act {
                tracks: &[(X, KEY), (Y, KEY)],
                ..REST
            },
            Swipe => Act {
                from: [-12., 0.],
                spring: Preset::Snappy,
                ..REST
            },
            Iris => Act {
                tracks: &[(X, IRIS), (Y, IRIS), (TURN, &[(0., 0.9), (260., 0.)])],
                ..REST
            },
            Chip => Act {
                tracks: &[(X, &[(0., -1.), (340., 1.)])],
                ..REST
            },
            Nudge => Act {
                parts: Parts::Dial,
                // (No way in from the side: its ring is turned, and would come from another one.)
                tracks: &[(X, NUDGE), (Y, NUDGE)],
                ..REST
            },
            // (They are drawn lying: 2 px high.)
            Flat => Act {
                parts: Parts::Row(60.),
                pivot: FOOT,
                tracks: &[(Y, &[(0., 6.), (110., 4.4), (330., 0.7), (420., 1.)])],
                ..REST
            },
        }
    }
    /// Play it on the pill or bubble whose layers start at `base`. A part that is not drawn
    /// there (a narrow pill has only the symbol) leaves it to the symbol.
    pub(crate) fn play(self, host: &Host, base: usize, motion: Motion) -> Result<()> {
        let act = self.act();
        let symbol = base + 2;
        let shown = |keys: Vec<usize>| -> Vec<usize> {
            let mut keys = keys;
            keys.retain(|k| host.layer(*k).is_ok());
            if keys.is_empty() && host.layer(symbol).is_ok() {
                keys.push(symbol)
            }
            keys
        };
        let battery = host.layer(base + 15).is_ok() && host.layer(base + 10).is_ok();
        let (keys, step) = match act.parts {
            Parts::Symbol => (shown(vec![symbol]), 0.),
            Parts::Dial => (shown(vec![symbol, base + 1, base + 4]), 0.),
            Parts::Battery if battery => (vec![base + 15], 0.),
            Parts::Battery => (shown(vec![]), 0.),
            Parts::Row(step) if battery => ((base..base + 5).collect(), step),
            Parts::Row(step) => (shown((base + 5..base + 9).collect()), step),
        };
        let motion = |preset| Motion { preset, ..motion };
        for (i, &key) in keys.iter().enumerate() {
            if !act.tracks.is_empty() {
                host.anchored(key, act.pivot)?;
            }
            if act.from != [0., 0.] {
                host.arrive(key, act.from, motion(act.spring))?;
            }
            for (name, frames) in act.tracks {
                keyframes(host, key, name, frames, i as f32 * step, motion(act.spring))?;
            }
        }
        Ok(())
    }
}
const BEAT: &[(f32, f32)] = &[
    (0., 1.),
    (120., 1.35),
    (250., 0.95),
    (370., 1.25),
    (520., 1.),
];
const NUDGE: &[(f32, f32)] = &[
    (0., 0.8),
    (130., 1.22),
    (260., 0.92),
    (380., 1.05),
    (480., 1.),
];
const STAMP: &[(f32, f32)] = &[(0., 1.7), (140., 0.88), (260., 1.)];
const LIGHT: &[(f32, f32)] = &[(0., 0.15), (200., 1.45), (380., 1.)];
const SIGNAL: &[(f32, f32)] = &[(0., 0.2), (300., 1.15), (430., 1.)];
const KEY: &[(f32, f32)] = &[(0., 1.), (80., 0.76), (190., 1.07), (270., 1.)];
const IRIS: &[(f32, f32)] = &[(0., 0.1), (240., 1.12), (360., 1.)];

/// One property of layer `key` through `frames` (ms, value), `delay` ms late: until then it
/// waits at the first value.
pub(crate) fn keyframes(
    host: &Host,
    key: usize,
    name: &str,
    frames: &[(f32, f32)],
    delay: f32,
    motion: Motion,
) -> Result<()> {
    let (Some(&(_, first)), Some(&(last, _))) = (frames.first(), frames.last()) else {
        return Ok(());
    };
    let layer = host.layer(key)?;
    let a = layer.Compositor()?.CreateScalarKeyFrameAnimation()?;
    let total = delay + last;
    if delay > 0. {
        a.InsertKeyFrame(0., first)?;
    }
    for &(ms, value) in frames {
        a.InsertKeyFrame((delay + ms) / total, value)?;
    }
    let mut length = a.Duration()?;
    length.Duration = (10_000. * total / motion.speed.clamp(0.5, 2.)) as i64;
    a.SetDuration(length)?;
    layer.StartAnimation(&name.into(), &a)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activities::Deck;
    use crate::animations::{Effects, resolve};
    use glass_sys::{
        file_tools::Why,
        live::{Confirm, Request, Snapshot},
        system_toasts::Toast as Change,
    };
    use glass_ui::{Node, Ui};
    use std::time::{Duration, Instant};

    /// The clock of every case: a timer of one second is done, a stopwatch has run a little.
    const NOW: u64 = 1000;
    fn data() -> Data {
        let mut d = Data::fixture(false);
        (d.on_battery, d.ac, d.charging) = (false, true, false);
        d
    }
    /// Every moment but the bin's page (`animations` tests that one), as it comes for real.
    fn cases() -> Vec<(Moment, Deck, Data)> {
        let deck = |f: &dyn Fn(&mut Deck)| {
            let mut deck = Deck::default();
            f(&mut deck);
            deck
        };
        let fixture = |name: &str| Deck::preview(name, 0);
        let live = |s: Snapshot| deck(&|d| d.live(s.clone(), NOW));
        let net = |on| Snapshot {
            internet: Some((1, on)),
            ..Default::default()
        };
        let toast = |change: Change| {
            let shown = Data {
                toast: Some(change),
                ..data()
            };
            deck(&|d| {
                d.update(&data(), &shown, NOW);
            })
        };
        let recording = || Snapshot {
            recording: Some(Instant::now()),
            ..Default::default()
        };
        let charging = || Data {
            charging: true,
            ..data()
        };
        let low = |percent| Data {
            battery: Some(percent),
            ac: false,
            ..data()
        };
        let mut all: Vec<_> = vec![
            (Bolt, toast(Change::Plugged(true, Some(64)))),
            (Unplug, toast(Change::Plugged(false, Some(64)))),
            (Hush, toast(Change::MicMuted(true))),
            (Speak, toast(Change::MicMuted(false))),
            (Dial, toast(Change::Mode(1))),
            (Key, toast(Change::Keyboard(2))),
            (Swipe, toast(Change::Touchpad(false))),
            (Iris, toast(Change::Camera(true))),
            (Lock, toast(Change::FnLock(true))),
            (Chip, toast(Change::Gpu(1))),
            (Full, toast(Change::ChargeLimit(80))),
            (Wind, deck(&|d| d.start_timer(90, NOW))),
            (Ring, deck(&|d| d.start_timer(1, 0))),
            (Lap, deck(&|d| d.start_stopwatch(NOW))),
            (Moonrise, deck(&|d| d.focus_changed("Work", NOW))),
            (Moonset, deck(&|d| d.focus_changed("Focus off", NOW))),
            (Page, fixture("calendar")),
            (Voices, fixture("call")),
            (Land, fixture("download")),
            (Sheet, fixture("copy")),
            (Snap, fixture("earbuds")),
            (Join, fixture("bluetooth")),
            (Lock, fixture("vpn")),
            (Beat, fixture("hotspot")),
            (Stamp, fixture("copied")),
            (Folder, fixture("shelf")),
            (Cloud, fixture("rain")),
            (Light, live(recording())),
            (
                Tick,
                deck(&|d| {
                    d.live(recording(), 0);
                    d.live(Snapshot::default(), NOW);
                }),
            ),
            (Rumble, deck(&|d| d.game_ended("x".into(), 3_600_000, NOW))),
            (
                SetDown,
                deck(&|d| {
                    let moved = Confirm {
                        what: "moved".into(),
                        count: 1,
                        ..Default::default()
                    };
                    d.request(Request::Confirm(moved), NOW)
                }),
            ),
            (Flicker, live(net(false))),
            (Signal, live(net(true))),
            (Sunrise, deck(&|d| d.greet(&data(), 500, NOW))),
            (Crank, fixture("job")),
            (Flat, fixture("headphones_out")),
            (
                Nudge,
                deck(&|d| {
                    d.ai(glass_sys::ai_door::Say::parse("needs_you x"), NOW);
                }),
            ),
            (
                Sway,
                deck(&|d| {
                    let failed = draw::job(1, Some(Err(Why::Broken)));
                    d.job(Some(failed), &Default::default(), NOW)
                }),
            ),
        ]
        .into_iter()
        .map(|(m, deck)| (m, deck, data()))
        .collect();
        let filling = deck(&|d| {
            d.update(&data(), &charging(), NOW);
        });
        all.push((Fill, filling, charging()));
        all.push((Sag(false), Deck::default(), low(15)));
        all.push((Sag(true), Deck::default(), low(8)));
        all
    }
    fn settings() -> Settings {
        let mut s = Settings::default();
        s.options.insert("anim_follow_windows".into(), "0".into());
        s
    }
    fn shown(
        ui: &Ui,
        s: &Settings,
        deck: &Deck,
        d: &Data,
    ) -> Result<(Placement, Node, Interaction)> {
        let h = Interaction {
            activities: deck.clone(),
            ..Default::default()
        };
        let (p, node) = draw::render(ui, 1440, s, d, Time::SAMPLE, &h, NOW)?;
        Ok((p, node, h))
    }
    /// The pill's base, and its area.
    fn place(p: &Placement) -> (usize, Rect) {
        match &p.toast {
            Some((r, _)) => (draw::toast_glyph() - 2, *r),
            None => (draw::island_base(), p.music),
        }
    }
    /// Its button is a real one, in the pill, and only while the pill has room for it.
    #[test]
    fn the_headphones_pill_has_its_words_and_resume() -> Result<()> {
        let ui = Ui::new_proof()?;
        let deck = Deck::preview("headphones_out", 0);
        let (mut p, node, _) = shown(&ui, &settings(), &deck, &data())?;
        let id = draw::resume_at(&p).ok_or("no Resume")?;
        let [x, y, w, h] = node.rect_of(id).ok_or("not drawn")?;
        let r = p.music;
        assert!(x >= r.x && x + w <= r.end(), "in the pill");
        assert!(y >= r.y && y + h <= r.y + r.h && w >= 50);
        let words = node.rect_of(draw::island_base() + 3).ok_or("words")?;
        assert!(words[0] + words[2] <= x, "the words end before it");
        p.music.w = 60;
        assert_eq!(draw::resume_at(&p), None);
        let (p, ..) = shown(&ui, &settings(), &Deck::preview("job", 0), &data())?;
        assert_eq!(draw::resume_at(&p), None);
        if let Some(dir) = std::env::var_os("GLASS_PICTURES") {
            glass_ui::diagnostics::png(
                &std::path::Path::new(&dir).join("headphones-out.png"),
                node.size().0 * 2,
                node.size().1 * 2,
                ui.offscreen(&node, 200)?,
            )?;
        }
        Ok(())
    }
    #[test]
    fn every_moment_is_short_its_own_and_ends_at_rest() {
        let mut seen: Vec<(Moment, String)> = Vec::new();
        for (m, ..) in cases() {
            let act = m.act();
            assert!(
                act.from != [0., 0.] || !act.tracks.is_empty(),
                "{m:?} is still"
            );
            for (name, frames) in act.tracks {
                let (ms, end) = *frames.last().expect("frames");
                assert_eq!(end, if *name == TURN { 0. } else { 1. }, "{m:?}");
                assert!(ms <= 650. && frames[0].0 == 0., "{m:?}");
                assert!(frames.is_sorted_by(|a, b| a.0 < b.0), "{m:?}");
            }
            // (Both low-battery steps sag.)
            let look = format!("{act:?}");
            let known = if let Sag(_) = m { Sag(true) } else { m };
            assert!(
                seen.iter().all(|(o, l)| (*o == known) == (*l == look)),
                "{m:?} moves like another one"
            );
            seen.push((known, look));
        }
    }
    /// A meeting that starts now rings like a timer that is done; the charger's percentage and
    /// a pill that only comes back to the front are no news.
    #[test]
    fn only_news_plays() {
        let deck = Deck::preview("calendar", 0);
        let o = Default::default();
        let mut item = deck.ordered(&o, &data(), NOW).remove(0);
        assert_eq!(Moment::arrival(&[], &item), Some(Page));
        assert_eq!(Moment::arrival(&[item.clone()], &item), None);
        let before = item.clone();
        item.progress = Some(0.);
        assert_eq!(Moment::arrival(&[before], &item), Some(Ring));
        let mut copied = item.clone();
        copied.kind = Kind::Copied;
        let first = copied.clone();
        copied.label.push('2');
        assert_eq!(Moment::arrival(&[first], &copied), Some(Stamp));
        let toast = |c| {
            let shown = Data {
                toast: Some(c),
                ..data()
            };
            let mut deck = Deck::default();
            deck.update(&data(), &shown, NOW);
            deck.toast(&Default::default(), NOW).expect("a toast")
        };
        let plug = |p| toast(Change::Plugged(true, Some(p)));
        assert_eq!(Moment::of_toast(None, &plug(64)), Some(Bolt));
        assert_eq!(Moment::of_toast(Some(&plug(64)), &plug(65)), None);
        let keys = |n| toast(Change::Keyboard(n));
        assert_eq!(Moment::of_toast(Some(&keys(1)), &keys(2)), Some(Key));
        assert_eq!(Moment::of_toast(Some(&keys(1)), &keys(1)), None);
    }
    /// The bar plays each one as it comes, once, and none with the switch off.
    #[test]
    fn the_bar_plays_each_moment_once_as_it_comes() -> Result<()> {
        let ui = Ui::new_proof()?;
        for (m, deck, d) in cases() {
            for on in [true, false] {
                let mut s = settings();
                if !on {
                    s.options.insert("anim_island_moments".into(), "0".into());
                }
                let (before, node, h) = shown(&ui, &s, &Deck::default(), &data())?;
                let mut host = ui.host(glass_ui::Kind::Bar, &node, 100, false)?;
                let mut fx = Effects::default();
                fx.apply(&mut host, None, &before, &s, &data(), &h)?;
                let (p, node, h) = shown(&ui, &s, &deck, &d)?;
                assert!(place(&p).1.w > 0, "{m:?} is not on the bar");
                host.animate_tree(node, resolve(&s, &d, Preset::Default, "island"))?;
                fx.moments.clear();
                fx.apply(&mut host, Some(&before), &p, &s, &d, &h)?;
                let played = std::mem::take(&mut fx.moments);
                assert_eq!(played, if on { vec![m] } else { vec![] }, "{m:?}");
                fx.apply(&mut host, Some(&p), &p, &s, &d, &h)?;
                assert!(fx.moments.is_empty(), "{m:?} again");
                // A bar made while it shows (after a game) has no news.
                fx.apply(&mut host, None, &p, &s, &d, &h)?;
                assert!(fx.moments.is_empty(), "{m:?} on a new bar");
            }
        }
        Ok(())
    }
    /// Unplugging and a low battery happen on battery only: "simple on battery" keeps them.
    #[test]
    fn battery_moments_play_on_battery_but_not_with_reduce_motion() -> Result<()> {
        let ui = Ui::new_proof()?;
        for (m, deck, mut d) in cases() {
            (d.on_battery, d.ac) = (true, false);
            for reduce in [false, true] {
                let mut s = settings();
                s.reduce = reduce;
                let (before, ..) = shown(&ui, &s, &Deck::default(), &data())?;
                let (p, node, h) = shown(&ui, &s, &deck, &d)?;
                let mut host = ui.host(glass_ui::Kind::Bar, &node, 100, false)?;
                let mut fx = Effects::default();
                fx.apply(&mut host, Some(&before), &p, &s, &d, &h)?;
                assert_eq!(
                    fx.moments.contains(&m),
                    m.of_battery() && !reduce,
                    "{m:?}, reduce {reduce}"
                );
            }
        }
        Ok(())
    }
    /// Seen frame by frame, off the screen: every moment really moves its pill, ends as it
    /// began, and leaves nothing running. `GLASS_PICTURES=<dir>` keeps the frames.
    #[test]
    fn each_moment_moves_in_frames_and_comes_to_rest() -> Result<()> {
        let ui = Ui::new_proof()?;
        let mut s = settings();
        // (A timer that is done also breathes and a charging battery pulses, loops of their own.)
        s.options.insert("anim_battery_charge".into(), "0".into());
        s.options.insert("anim_live_bubbles".into(), "0".into());
        let dir = std::env::var_os("GLASS_PICTURES").map(std::path::PathBuf::from);
        for (m, deck, d) in cases() {
            let (p, node, h) = shown(&ui, &s, &deck, &d)?;
            let mut host = ui.host(glass_ui::Kind::Bar, &node, 200, false)?;
            Effects::default().apply(&mut host, None, &p, &s, &d, &h)?;
            let (base, r) = place(&p);
            let mut seen = glass_ui::diagnostics::Observer::proof(&host)?;
            let mut frames = |ms: u64, name: &str| -> Result<Vec<(u128, Vec<u8>)>> {
                let (mut out, start) = (Vec::new(), Instant::now());
                while start.elapsed() < Duration::from_millis(ms) {
                    glass_ui::Input::pump(&mut [])?;
                    glass_ui::Input::wait(&host, Duration::from_millis(2))?;
                    let at = start.elapsed().as_millis();
                    let file = dir
                        .as_ref()
                        .map(|d| d.join(format!("{m:?}-{name}{at:04}.png")));
                    seen.inspect_fixture(file.as_deref(), |w, _, px| {
                        let row = |y: u32| {
                            let from = ((2 * y * w + 2 * r.x) * 4) as usize;
                            &px[from..from + 8 * r.w as usize]
                        };
                        out.push((at, (r.y..r.y + r.h).flat_map(row).copied().collect()));
                    })?;
                }
                Ok(out)
            };
            let rest = frames(500, "rest-")?.pop().ok_or("no frame")?.1;
            let on = Motion {
                preset: Preset::Bouncy,
                live: true,
                fade: false,
                instant: false,
                speed: 1.,
            };
            let far = |a: &[u8], b: &[u8]| {
                a.iter()
                    .zip(b)
                    .filter(|(a, b)| a.abs_diff(**b) > 24)
                    .count()
            };
            // (A jump shows in no frame or one. A busy PC drops frames: it gets three tries.)
            let mut moved = 0;
            for _ in 0..3 {
                m.play(&host, base, on)?;
                let run = frames(1300, "")?;
                moved = run.iter().filter(|f| far(&f.1, &rest) > 12).count();
                let end = run.last().ok_or("no frame")?;
                println!(
                    "{m:?}: {} frames, {moved} away from rest, last at {} ms",
                    run.len(),
                    end.0
                );
                let left = far(&end.1, &rest);
                assert!(left <= 12, "{m:?} does not come back: {left}");
                assert!(end.0 < 1200, "{m:?} still draws at {} ms", end.0);
                if moved >= 6 {
                    break;
                }
            }
            // (Writing the pictures takes most of the frames.)
            assert!(moved >= 6 || dir.is_some(), "{m:?}: {moved} frames moved");
        }
        Ok(())
    }
}
