//! The app that makes sound: a speaker on its icon while it is heard, a crossed one while it is
//! muted, and "Mute" and the volume in its right-click menu. All of it is
//! `glass_sys::app_sound`: it finds the apps, tells when something changes, and remembers and
//! takes back the mutes.
use super::*;
use glass_sys::app_sound::{App, AppSound, Snapshot, Watch};
use glass_ui::{Appear, Paint};
use std::sync::Arc;

/// The switch for the marks; the menu rows stay without them.
pub(super) const MARKS: &str = "dock_sound_marks";
/// What an icon says about its app's sound.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub(super) enum Mark {
    #[default]
    None,
    Playing,
    Muted,
}
/// An app's own line to its sound, for its open menu.
pub(super) struct Own {
    sound: AppSound,
    key: String,
    pub muted: bool,
}
impl Own {
    pub fn toggle(&self) {
        self.sound.set_mute(&self.key, !self.muted);
    }
    pub fn volume(&self, value: f32) {
        self.sound.set_volume(&self.key, value);
    }
}
/// The line to the apps' sound. None in a game.
pub(super) struct Ear {
    sound: AppSound,
    watch: Watch,
    seen: Option<Arc<Snapshot>>,
    lively: bool,
}
impl Ear {
    pub fn new(sound: AppSound, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            watch: sound.watch(wake),
            sound,
            seen: None,
            lively: false,
        }
    }
    /// Whether the icons show who is heard now (else nobody measures it).
    pub fn show(&mut self, on: bool) {
        if self.lively != on {
            self.lively = on;
            self.watch.show_activity(on);
        }
    }
    /// True when the marks may have changed.
    pub fn heard(&mut self) -> bool {
        let new = self.watch.snapshot();
        let same = match (&self.seen, &new) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        self.seen = new;
        !same
    }
    /// "Mute" and the volume on top of the menu of an app that has sound.
    pub fn offer(&self, item: &Item, ask: &mut actions::Ask, rows: &mut Vec<menu::Row>) {
        let Some(app) = self.seen.as_ref().and_then(|s| own(item, s)) else {
            return;
        };
        ask.sound = Some(Own {
            sound: self.sound.clone(),
            key: app.key.clone(),
            muted: app.muted,
        });
        let new = menu::sound_rows(app.muted, app.volume, browser(&app.path));
        rows.splice(0..0, new);
    }
}
/// The app behind a tile: one of its processes, its program or its Store id. Every Chrome profile
/// and installed web app is the one browser, which Windows mutes as a whole.
fn own<'a>(item: &Item, now: &'a Snapshot) -> Option<&'a App> {
    let Key::App(Identity::Exe(id) | Identity::App(id)) = &item.key else {
        return None;
    };
    let of_windows = (item.windows.iter())
        .flat_map(|w| [Some(w.path.as_str()), w.aumid.as_deref()])
        .flatten();
    let names: Vec<&str> = of_windows
        .chain([id.as_str()])
        .filter(|n| !n.is_empty())
        .collect();
    now.apps.iter().find(|a| {
        item.windows.iter().any(|w| a.pids.contains(&w.pid))
            || (names.iter())
                .any(|n| n.eq_ignore_ascii_case(&a.path) || n.eq_ignore_ascii_case(&a.key))
    })
}
fn browser(path: &str) -> bool {
    Path::new(path).file_stem().is_some_and(|stem| {
        ["Browser", "Firefox"]
            .iter()
            .flat_map(|s| progress::programs(s))
            .any(|p| stem.eq_ignore_ascii_case(p))
    })
}
/// Puts the marks on, as of now; no `ear`: none.
pub(super) fn set(slots: &mut [Slot], ear: Option<&Ear>) {
    let now = ear.and_then(|e| e.seen.as_ref());
    for s in slots {
        s.sound = match now.and_then(|n| own(&s.item, n)) {
            Some(a) if a.muted => Mark::Muted,
            Some(a) if a.playing => Mark::Playing,
            _ => Mark::None,
        };
    }
}
/// The side of a mark, DIP. It sits in the top left corner: a count has the right one.
const SIDE: u32 = 16;
/// The mark on tile `id`: dark glass with a speaker. The playing one fades with the sound; the
/// crossed one fades in as its inner layer pops ([`pop`]).
pub(super) fn chip(ui: &Ui, mark: Mark, id: usize) -> Result<Option<Node>> {
    let (glyph, key) = match mark {
        Mark::None => return Ok(None),
        Mark::Playing => ('\u{e995}', draw::PLAYS),
        Mark::Muted => ('\u{e74f}', draw::MUTED),
    };
    let clear = (glass_ui::optical_mix() * 100.).round() as u8;
    let sign = ui.symbol(glyph, 9., 0xffffffff)?;
    let (w, h) = sign.size();
    let at = |v: u32| SIDE.saturating_sub(v) / 2;
    let face = Node::leaf(
        SIDE,
        SIDE,
        Paint::Rect {
            argb: glass_ui::inner(0xe821252b, clear),
            radius: SIDE as f32 / 2.,
            border: Some(0x70ffffff),
        },
    )?
    .keyed(draw::CHIP + key + id)
    .with_children(vec![
        (0, 0, glass_ui::face_light(SIDE, true)?),
        (at(w), at(h), sign),
    ])?;
    let fade = |ms, preset| Appear {
        ms,
        scale: 1.,
        ..preset
    };
    let out = if mark == Mark::Muted {
        Appear {
            scale: 0.6,
            ..Appear::EXIT
        }
    } else {
        fade(200., Appear::EXIT)
    };
    Ok(Some(
        Node::leaf(SIDE, SIDE, Paint::Empty)?
            .keyed(key + id)
            .entering(fade(150., Appear::ENTER))
            .leaving(out)
            .with_children(vec![(0, 0, face)])?,
    ))
}
/// The crossed speaker of a tile that was just muted springs onto the icon.
pub(super) fn pop(host: &mut Host, id: usize, motion: Motion) -> Result<()> {
    Ok(host.pop(draw::CHIP + draw::MUTED + id, 0.4, Preset::Bouncy, motion)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glass_sys::{
        app_sound::{Fake, Session},
        desktop::dock::AppWindow,
    };
    use std::time::Instant;

    const MUSIC: &str = r"C:\Apps\Music.exe";
    const CHROME: &str = r"C:\b\chrome.exe";
    fn app(id: Identity, windows: &[(u32, &str, Option<&str>)]) -> Item {
        let window = |&(pid, path, aumid): &(u32, &str, Option<&str>)| AppWindow {
            id: 0,
            pid,
            path: path.into(),
            aumid: aumid.map(Into::into),
            minimized: true,
            foreground: false,
            tucked: false,
        };
        Item {
            key: Key::App(id),
            pinned: true,
            windows: windows.iter().map(window).collect(),
        }
    }
    fn exe(path: &str) -> Identity {
        Identity::Exe(path.to_lowercase())
    }
    fn slot(item: Item) -> Slot {
        Slot {
            id: 8,
            item,
            image: None,
            badge: 0,
            calm: false,
            downloading: false,
            bar: None,
            sound: Mark::None,
            look: Worn::default(),
            turn: 0,
            name: String::new(),
        }
    }
    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(5), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fn ear(sessions: Vec<Session>) -> (Ear, Fake) {
        let (sound, fake) = AppSound::fake(sessions);
        let mut ear = Ear::new(sound, || ());
        until("a first list", || ear.heard());
        (ear, fake)
    }
    fn mark_of(ear: &Ear, item: &Item) -> Mark {
        let mut slots = [slot(item.clone())];
        set(&mut slots, Some(ear));
        slots[0].sound
    }
    fn motion() -> Motion {
        Motion::resolve(Preset::Default, "layout", |_| None, true, false, false)
    }

    #[test]
    fn a_sound_finds_its_icon() {
        let mut store = Session::fake(3, r"C:\Program Files\WindowsApps\V\player.exe");
        store.app = "vendor.player!app".into();
        let (ear, _fake) = ear(vec![
            Session::fake(1, MUSIC),
            Session::fake(2, CHROME),
            store,
        ]);
        let now = ear.seen.as_ref().expect("a list");
        let of = |item: &Item| own(item, now).map(|a| a.pids[0]);
        // A closed one in the tray, by its program; an open one by its process too.
        assert_eq!(of(&app(exe(MUSIC), &[])), Some(1));
        let updated = r"C:\Apps\2\Music.exe";
        assert_eq!(of(&app(exe(updated), &[(1, updated, None)])), Some(1));
        // The browser plays in a process that has no window; its web apps and profiles are it.
        let tab = (40, CHROME, Some("Chrome._crx_abc"));
        let web = app(Identity::App("chrome._crx_abc".into()), &[tab]);
        assert_eq!(of(&web), Some(2));
        // A Store app with no window left.
        let store = app(Identity::App("Vendor.Player!App".into()), &[]);
        assert_eq!(of(&store), Some(3));
        let other = r"C:\Apps\Notes.exe";
        assert_eq!(of(&app(exe(other), &[(9, other, None)])), None);
        // Windows told nothing about it: no name is not a match.
        assert_eq!(of(&app(exe(other), &[(9, "", None)])), None);
        let fixed = Item {
            key: Key::Fixed(glass_core::dock::Fixed::Apps),
            pinned: true,
            windows: vec![],
        };
        assert_eq!(of(&fixed), None);
        assert!(browser(CHROME) && browser(r"C:\f\Firefox.exe") && !browser(MUSIC));
    }
    #[test]
    fn the_mark_goes_with_the_sound() {
        let (mut ear, fake) = ear(vec![Session::fake(1, MUSIC)]);
        let item = app(exe(MUSIC), &[]);
        fake.change(|w| w.loud = vec![1]);
        std::thread::sleep(Duration::from_millis(50));
        ear.heard();
        assert_eq!(mark_of(&ear, &item), Mark::None, "nobody looks");
        assert_eq!(fake.world().peaks, 0, "nothing is measured then");
        ear.show(true);
        until("playing", || {
            ear.heard();
            mark_of(&ear, &item) == Mark::Playing
        });
        assert!(!ear.heard(), "no redraw while nothing changes");
        fake.change(|w| w.loud.clear());
        until("quiet", || {
            ear.heard();
            mark_of(&ear, &item) == Mark::None
        });
        fake.change(|w| w.sessions[0].muted = true);
        until("muted", || {
            ear.heard();
            mark_of(&ear, &item) == Mark::Muted
        });
        let mut slots = [slot(item)];
        slots[0].sound = Mark::Muted;
        let was = slots.clone();
        set(&mut slots, None);
        assert_eq!(slots[0].sound, Mark::None, "switched off");
        assert!(!same_slots(&was, &slots), "a new mark is drawn");
    }
    /// The rows of an app with sound, over the ones it had; what they do; and the volume slider.
    #[test]
    fn the_menu_mutes_and_turns_the_app() -> Result<()> {
        let (mut ear, fake) = ear(vec![Session::fake(1, MUSIC), Session::fake(2, CHROME)]);
        fake.change(|w| w.sessions[0].volume = 0.4);
        until("the volume", || {
            ear.heard();
            let seen = ear.seen.as_ref();
            seen.is_some_and(|s| s.apps.iter().any(|a| a.volume == 0.4))
        });
        let ui = Ui::new_proof()?;
        let quiet = r"C:\Apps\Notes.exe";
        let items = [MUSIC, CHROME, quiet].map(|p| app(exe(p), &[]));
        let slots = Cache::default().slots(items.to_vec(), &HashMap::new());
        let style = (48, glass_ui::Material::default(), 0x182233);
        let s = Scene::present(&ui, None, slots, style, Edge::Bottom, motion(), true)?;
        let open = |i: usize| -> Result<(actions::Ask, Vec<menu::Row>, Vec<menu::Row>)> {
            let menu = actions::Actions::default().menu(&s, s.slots[i].id);
            let (mut ask, before) = menu.ok_or("menu")?;
            let mut rows = before.clone();
            ear.offer(&s.slots[i].item, &mut ask, &mut rows);
            Ok((ask, before, rows))
        };
        let (_, before, rows) = open(2)?;
        assert_eq!(rows, before, "no sound, no rows");
        let (_, _, rows) = open(1)?;
        assert_eq!(rows[0].hint, "whole browser");
        let (ask, before, rows) = open(0)?;
        assert_eq!(rows[3..], before, "the old rows, in their order");
        assert_eq!((rows[0].label.as_str(), rows[0].checked), ("Mute", false));
        assert_eq!((rows[0].id, rows[0].hint), (menu::MUTE, ""));
        assert_eq!(rows[1].level, Some(0.4));
        assert!(rows[2].label.is_empty());
        // (nothing else in the Dock answers to their numbers)
        assert!((0..2).all(|i| menu::choice(rows[i].id, &[]).is_none()));

        let own = ask.sound.as_ref().ok_or("sound")?;
        own.toggle();
        until("mute", || fake.world().sessions[0].muted);
        assert!(!fake.world().sessions[1].muted, "only that app");
        let again = Own {
            sound: own.sound.clone(),
            key: own.key.clone(),
            muted: true,
        };
        again.toggle();
        until("unmute", || !fake.world().sessions[0].muted);

        popups::slider_proof(&ui, ask, rows, motion())?;
        until("volume", || fake.world().sessions[0].volume == 0.55);
        assert_eq!(fake.world().sessions[1].volume, 1.);
        Ok(())
    }
    /// How much of the icon's corner differs from the bare tile, frame by frame: the playing mark
    /// fades in, the crossed one springs past its size, both rest, and nothing is left at the end.
    #[test]
    fn the_crossed_speaker_pops_and_the_speaker_fades() -> Result<()> {
        // (a busy PC shows this hidden window too few frames: it may try again)
        let mut last = String::new();
        for _ in 0..5 {
            last = match watch_marks()? {
                None => return Ok(()),
                Some(seen) => seen,
            };
        }
        Err(last.into())
    }
    fn watch_marks() -> Result<Option<String>> {
        let ui = Ui::new_proof()?;
        let style = (48, glass_ui::Material::default(), 0x182233);
        let first = vec![slot(app(exe(MUSIC), &[]))];
        let present = |old, sound| {
            let mut slots = first.clone();
            slots[0].sound = sound;
            Scene::present(&ui, old, slots, style, Edge::Bottom, motion(), true)
        };
        let mut s = present(None, Mark::None)?;
        let mut shot = glass_ui::diagnostics::Observer::proof(&s.host)?;
        let [x, y, w, _] = s.areas[0].1;
        let k = s.host.scale();
        // The tile's corner and 3 DIP round it (its art is 48 DIP, 9 under the plate's top).
        let from = [x + (w - 48) / 2 - 3, y + 6].map(|v| (v as f32 * k) as usize);
        let side = (24. * k) as usize;
        let mut watch = |host: &Host, ms: u64| -> Result<Vec<Vec<[u8; 4]>>> {
            let (start, mut out) = (Instant::now(), vec![]);
            while start.elapsed() < Duration::from_millis(ms) {
                Input::pump(&mut [])?;
                Input::wait(host, Duration::from_millis(3))?;
                shot.inspect_fixture(None, |w, _, px| {
                    let px = px.as_chunks::<4>().0;
                    let row = |r| &px[(from[1] + r) * w as usize + from[0]..][..side];
                    out.push((0..side).flat_map(row).copied().collect());
                })?;
            }
            Ok(out)
        };
        let bare = watch(&s.host, 400)?.pop().ok_or("a frame")?;
        let off = |a: &[u8; 4], b: &[u8; 4]| -> u32 {
            (0..3).map(|i| u32::from(a[i].abs_diff(b[i]))).sum()
        };
        let sum = |f: &Vec<[u8; 4]>| f.iter().zip(&bare).map(|(a, b)| off(a, b)).sum::<u32>();
        let area = |f: &Vec<[u8; 4]>| f.iter().zip(&bare).filter(|(a, b)| off(a, b) > 40).count();

        s = present(Some(s), Mark::Playing)?;
        let fade: Vec<u32> = watch(&s.host, 500)?.iter().map(sum).collect();
        let full = *fade.last().ok_or("a frame")?;
        let steps = (fade.iter()).filter(|v| (full / 10..full * 9 / 10).contains(*v));
        let faded = steps.count();
        s = present(Some(s), Mark::None)?;
        let gone = watch(&s.host, 500)?.last().map(sum);
        assert!(full > 5000 && gone < Some(full / 50), "{full} {gone:?}");

        s = present(Some(s), Mark::Muted)?;
        let pop: Vec<usize> = watch(&s.host, 900)?.iter().map(area).collect();
        let rest = *pop.last().ok_or("a frame")?;
        let most = pop.iter().max().copied().unwrap_or_default();
        let small = pop.iter().filter(|a| (1..rest * 9 / 10).contains(*a));
        let small = small.count();
        let still = watch(&s.host, 200)?;
        assert!(still.iter().all(|f| area(f) == rest), "it rests");
        // Another redraw of the same tile does not pop it again.
        let mut slots = s.slots.clone();
        slots[0].name = "Music".into();
        s = Scene::present(&ui, Some(s), slots, style, Edge::Bottom, motion(), true)?;
        let after = watch(&s.host, 200)?;
        assert!(after.iter().all(|f| area(f) == rest), "it pops once");
        assert!(!s.host.visible());
        let good = faded >= 3 && small >= 2 && most > rest;
        Ok((!good).then(|| format!("{faded} fading, {small} small, {most} over {rest}")))
    }
    /// Both marks and the menu in either look: `SOUND_SHOTS` = a folder for the pictures.
    #[test]
    fn the_marks_and_the_rows_are_drawn_in_every_glass() -> Result<()> {
        use glass_ui::Tone;
        let ui = Ui::new_proof()?;
        let png = |name: String, (w, h): (u32, u32), tree: &Node| -> Result<()> {
            let px = ui.offscreen(tree, 200)?;
            assert!(px.iter().any(|v| *v > 0));
            if let Some(dir) = std::env::var_os("SOUND_SHOTS") {
                let path = Path::new(&dir).join(name);
                glass_ui::diagnostics::png(&path, w * 2, h * 2, px)?;
            }
            Ok(())
        };
        let marks = [Mark::None, Mark::Playing, Mark::Muted];
        let slots: Vec<Slot> = (marks.iter().enumerate())
            .map(|(i, mark)| Slot {
                id: 8 * (i + 1),
                sound: *mark,
                badge: 3,
                bar: Some(Some(0.5)),
                ..slot(app(exe(MUSIC), &[]))
            })
            .collect();
        for on in [Tone::Dark, Tone::Light] {
            for level in [0, 100] {
                glass_sys::tint::force_liquid(Some(level));
                let glass = glass_ui::Material::default();
                let f = draw::frame(&ui, &slots, 48, Edge::Bottom, 900, glass, on.ground())?;
                png(format!("dock-{on:?}-{level}.png"), f.tree.size(), &f.tree)?;
                popups::wear(on);
                let mut rows = menu::sound_rows(true, 0.4, true).to_vec();
                rows.extend(menu::trash_rows([true; 6]));
                let card = menu::card(&ui, &rows, Some(menu::KEY + 1))?;
                png(format!("menu-{on:?}-{level}.png"), card.size(), &card)?;
                popups::wear(Tone::Dark);
                glass_sys::tint::force_liquid(None);
            }
        }
        Ok(())
    }
    /// In a game nothing listens, and only the shell's own Dock does.
    #[test]
    fn the_loop_listens_only_outside_games() {
        let source = include_str!("lib.rs");
        for call in [
            "let listen = !blocked && preview::in_shell();",
            "ear.show(sound_marks && scene.as_ref().is_some_and(|s| !s.away))",
            "e.offer(&slot.item, &mut ask, &mut rows)",
        ] {
            assert!(source.contains(call), "{call}");
        }
        assert_eq!(source.matches("sound::set(&mut slots, marking").count(), 2);
    }
    #[test]
    fn the_switch_is_on_until_turned_off() -> std::io::Result<()> {
        let file = std::env::temp_dir().join(format!("dock-sound-{}.txt", std::process::id()));
        std::fs::write(&file, "dock_sound_marks=0\n")?;
        let off = switched(Some(&file), MARKS);
        std::fs::write(&file, "minimize_fx=0\n")?;
        let on = switched(Some(&file), MARKS);
        std::fs::remove_file(&file)?;
        assert!(!off && on && switched(None, MARKS));
        Ok(())
    }
}
