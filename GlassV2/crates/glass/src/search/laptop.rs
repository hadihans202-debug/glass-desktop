//! Laptop commands: "dark", "brightness 40", "keep awake 1 hour" as rows that carry their own
//! switch, slider or mode dot. The words are `spotlight::laptop`; here are the state, the one
//! worker and the drawing.
use super::control;
use super::*;
use glass_sys::controls::{
    Command, Failure, Worker,
    system::{Status, Toggle, request_appearance},
};
use glass_sys::panel_data::Snapshot;
use glass_sys::quick::APPEARANCE;
use spotlight::laptop::{Ask, Awake, Look, asks};

/// The control of row `slot` is this and the slot times 4.
pub(super) const LAPTOP: usize = 1 << 46;
const SLIDER: u32 = 120;
const NOTE_PLAIN: &str = "Laptop";

/// A row's control: its place, its node and its click area.
pub(super) type Control = (u32, u32, Node, [u32; 4]);

/// What a row's control shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shown {
    Switch(bool),
    Dot(bool),
    Slider(u8),
}

/// The laptop's state and the worker that reads and changes it. One worker for the life of
/// Spotlight's thread: dropping it would drop a command still in line.
#[derive(Default)]
pub(super) struct Desk {
    worker: Option<Worker>,
    pub(super) data: Option<Snapshot>,
    pub(super) status: Option<Status>,
    /// Commands pressed before the first read, which binds the devices and modes.
    queued: Vec<Command>,
    asked: bool,
    failed: Option<(Ask, &'static str)>,
    /// The saved appearance (`APPEARANCE`) and keep-awake words.
    pub(super) theme: usize,
    /// Whether apps are light now, whatever is saved: read once per opening.
    light: bool,
    pub(super) awake: String,
    #[cfg(test)]
    pub(super) sent: Vec<Command>,
}
impl Desk {
    /// Makes the worker (a real window only) and asks for one read per opening.
    fn start(&mut self, live: bool) {
        if live && self.worker.is_none() {
            self.worker = Worker::new(true, preview::wake()).ok();
        }
        if let Some(w) = &self.worker
            && !self.asked
        {
            w.request();
            w.request_system(false);
            self.asked = true;
        }
    }
    /// Closing: the next opening reads afresh. Commands on their way stay.
    pub(super) fn forget(&mut self) {
        self.asked = false;
        self.failed = None;
        if self.queued.is_empty() {
            (self.data, self.status) = (None, None);
        }
    }
    fn submit(&mut self, command: Command) {
        #[cfg(test)]
        self.sent.push(command.clone());
        if let Some(w) = &self.worker
            && !w.submit(command.clone())
        {
            self.refused(&command, Failure::Failed);
            if let Some((_, why)) = &mut self.failed {
                *why = "Windows is busy. Try again.";
            }
        }
    }
    fn send(&mut self, command: Command) {
        if self.data.is_none() {
            self.queued.push(command);
        } else {
            self.submit(command);
        }
    }
    /// The first read is in: what waited for it goes.
    pub(super) fn read(&mut self, data: Snapshot) {
        self.data = Some(data);
        for command in std::mem::take(&mut self.queued) {
            // What was asked shows on the new read too.
            self.show(&command);
            self.submit(command);
        }
    }
    /// The state as the command will leave it, so the control moves at once.
    fn show(&mut self, command: &Command) {
        let toggles = self.status.as_mut().map(|s| &mut s.toggles);
        if let Command::Toggle(t, on) = command {
            if let Some(toggles) = toggles {
                toggles[*t as usize] = Some(*on);
            }
            return;
        }
        let Some(d) = &mut self.data else {
            return;
        };
        match *command {
            Command::Volume(v) => d.volume = Some(v),
            Command::Mute(m) => d.muted = Some(m),
            Command::Brightness(v) => d.brightness = Some(v),
            Command::Wifi(on) => d.wifi = Some(on),
            Command::Bluetooth(on) => d.bluetooth = Some(on),
            Command::PowerPlan(id) => d.plans.iter_mut().for_each(|p| p.active = p.id == id),
            _ => {}
        }
    }
    /// A finished command that Windows turned down: the note says so, and the real state is
    /// read again, so the control springs back.
    fn refused(&mut self, command: &Command, why: Failure) {
        let ask = match command {
            Command::Volume(_) => Ask::Volume(None),
            Command::Mute(_) => Ask::Mute(None),
            Command::Brightness(_) => Ask::Brightness(None),
            Command::Wifi(_) => Ask::Wifi(None),
            Command::Bluetooth(_) => Ask::Bluetooth(None),
            Command::PowerPlan(id) => Ask::Mode(*id),
            Command::Toggle(Toggle::NightLight, _) => Ask::Night(None),
            Command::Toggle(Toggle::Saver, _) => Ask::Saver(None),
            _ => return,
        };
        let why = match (why, ask) {
            (Failure::Disabled, _) => "Paused while a game is running",
            (_, Ask::Mode(_)) => "Needs G-Helper running",
            (Failure::Unavailable, _) => "Not on this PC",
            _ => "Windows didn't allow it",
        };
        self.failed = Some((ask, why));
        if let Some(w) = &self.worker {
            w.request();
            w.request_system(false);
        }
    }
    /// Takes what the worker brought. True: draw again.
    fn poll(&mut self) -> bool {
        let mut changed = false;
        while let Some(update) = self.worker.as_ref().and_then(Worker::try_take) {
            if let Some(status) = update.system {
                self.status = Some(status);
                changed = true;
            }
            if let Some(data) = update.data {
                self.read(data);
                changed = true;
            }
            for (command, result) in update.done {
                if let Err(why) = result {
                    self.refused(&command, why);
                    changed = true;
                }
            }
        }
        changed
    }
    /// None until the real state is known.
    pub(super) fn shown(&self, ask: Ask) -> Option<Shown> {
        use Shown::*;
        let toggle = |t| self.status.as_ref().and_then(|s| s.get(t)).map(Switch);
        let data = self.data.as_ref();
        match ask {
            Ask::Appearance(Some(Look::Auto)) => Some(Switch(self.theme == Look::Auto as usize)),
            Ask::Appearance(Some(Look::Light)) => Some(Switch(self.light)),
            Ask::Appearance(_) => Some(Switch(!self.light)),
            Ask::Awake(a) => Some(Switch(self.awake == word(a))),
            Ask::Mode(id) => data?
                .plans
                .iter()
                .find(|p| p.id == id)
                .map(|p| Dot(p.active)),
            Ask::Mute(_) => data?.muted.map(Switch),
            Ask::Volume(_) => data?.volume.map(Slider),
            Ask::Brightness(_) => data?.brightness.map(Slider),
            Ask::Night(_) => toggle(Toggle::NightLight),
            Ask::Saver(_) => toggle(Toggle::Saver),
            Ask::Wifi(_) => data?.wifi.map(Switch),
            Ask::Bluetooth(_) => data?.bluetooth.map(Switch),
        }
    }
    /// Enter or a click: the switch flips (to what the words ask, the first time), the number
    /// is set, the mode picked. `save` writes a setting; the keys it got come back.
    pub(super) fn enter(&mut self, ask: Ask, save: impl FnOnce(&str, &str)) {
        self.failed = None;
        let to = |want: Option<bool>, now: bool| want.filter(|w| *w != now).unwrap_or(!now);
        let command = match (ask, self.shown(ask)) {
            (Ask::Appearance(look), Some(Shown::Switch(on))) => {
                let look = look.unwrap_or(Look::Dark);
                let mode = match (on, look) {
                    (false, _) => look as usize,
                    (true, Look::Dark) => Look::Light as usize,
                    (true, _) => Look::Dark as usize,
                };
                self.theme = mode;
                if mode != Look::Auto as usize {
                    self.light = mode == Look::Light as usize;
                }
                save("appearance", APPEARANCE[mode]);
                return;
            }
            (Ask::Awake(a), Some(Shown::Switch(on))) => {
                // (not `Toggle::Awake`: that one ends with the worker that asked)
                self.awake = if on { "off" } else { word(a) }.into();
                save("keep_awake", &self.awake);
                return;
            }
            (Ask::Mode(id), Some(Shown::Dot(false))) => Command::PowerPlan(id),
            (Ask::Mute(want), Some(Shown::Switch(on))) => Command::Mute(to(want, on)),
            (Ask::Volume(Some(v)), Some(Shown::Slider(_))) => Command::Volume(v),
            (Ask::Brightness(Some(v)), Some(Shown::Slider(_))) => Command::Brightness(v),
            (Ask::Night(want), Some(Shown::Switch(on))) => {
                Command::Toggle(Toggle::NightLight, to(want, on))
            }
            (Ask::Saver(want), Some(Shown::Switch(on))) => {
                Command::Toggle(Toggle::Saver, to(want, on))
            }
            (Ask::Wifi(want), Some(Shown::Switch(on))) => Command::Wifi(to(want, on)),
            (Ask::Bluetooth(want), Some(Shown::Switch(on))) => Command::Bluetooth(to(want, on)),
            // Not read yet: the flip is not known, so nothing is guessed.
            _ => return,
        };
        self.show(&command);
        self.send(command);
    }
    /// A slider dragged or stepped to `v`.
    pub(super) fn slide(&mut self, ask: Ask, v: u8) {
        let command = match (ask, self.shown(ask)) {
            (Ask::Volume(_), Some(Shown::Slider(was))) if was != v => Command::Volume(v),
            (Ask::Brightness(_), Some(Shown::Slider(was))) if was != v => Command::Brightness(v),
            _ => return,
        };
        self.failed = None;
        self.show(&command);
        self.send(command);
    }
    fn note(&self, ask: Ask) -> &'static str {
        match self.failed {
            Some((failed, why)) if same(failed, ask) => why,
            _ if matches!(ask, Ask::Wifi(_)) && self.shown(ask) == Some(Shown::Switch(true)) => {
                "You will be offline"
            }
            _ => NOTE_PLAIN,
        }
    }
}
/// The same control, whatever the words asked of it.
fn same(a: Ask, b: Ask) -> bool {
    match (a, b) {
        (Ask::Mode(a), Ask::Mode(b)) => a == b,
        _ => std::mem::discriminant(&a) == std::mem::discriminant(&b),
    }
}
/// The `keep_awake` setting's word.
fn word(a: Awake) -> &'static str {
    match a {
        Awake::Hour => "hour",
        Awake::Always => "always",
        Awake::Off => "off",
    }
}
fn title(ask: Ask) -> String {
    let name = match ask {
        Ask::Appearance(Some(Look::Light)) => "Light mode",
        Ask::Appearance(Some(Look::Auto)) => "Automatic appearance",
        Ask::Appearance(_) => "Dark mode",
        Ask::Mode(2) => "Silent mode",
        Ask::Mode(0) => "Balanced mode",
        Ask::Mode(_) => "Turbo mode",
        Ask::Mute(_) => "Mute",
        Ask::Volume(Some(v)) => return format!("Volume {v}%"),
        Ask::Volume(None) => "Volume",
        Ask::Brightness(Some(v)) => return format!("Brightness {v}%"),
        Ask::Brightness(None) => "Brightness",
        Ask::Night(_) => "Night light",
        Ask::Saver(_) => "Battery saver",
        Ask::Awake(Awake::Hour) => "Keep awake for 1 hour",
        Ask::Awake(Awake::Always) => "Keep awake",
        Ask::Awake(Awake::Off) => "Stop keeping awake",
        Ask::Wifi(_) => "Wi-Fi",
        Ask::Bluetooth(_) => "Bluetooth",
    };
    name.into()
}
pub(super) fn sign(ask: Ask) -> char {
    match ask {
        Ask::Appearance(_) => '\u{e793}',
        Ask::Mode(_) => '\u{ec4a}',
        Ask::Mute(_) => '\u{e74f}',
        Ask::Volume(_) => '\u{e767}',
        Ask::Brightness(_) => '\u{e706}',
        Ask::Night(_) => '\u{e708}',
        Ask::Saver(_) => '\u{e863}',
        Ask::Awake(_) => '\u{e7b3}',
        Ask::Wifi(_) => '\u{e701}',
        Ask::Bluetooth(_) => '\u{e702}',
    }
}

impl State {
    /// The laptop rows for the typed words, above everything else.
    pub(super) fn laptop_rows(&mut self) {
        if !self.laptop_on || self.chip != 0 {
            return;
        }
        let found = asks(self.query.trim());
        if found.is_empty() {
            return;
        }
        let term = self.query.trim().to_lowercase();
        // Enter on these cuts a connection: two or three letters are too few to put them on top.
        let cuts = term.chars().count() < 4
            && (found.iter()).any(|a| matches!(a, Ask::Wifi(None) | Ask::Bluetooth(None)));
        let at = if cuts {
            // Under a row that stays: a late answer can take a carried file away.
            let stays = |r: &Row| {
                !r.target.tail() && !matches!(r.target, Target::Local(shell::Hit::Item { .. }))
            };
            let Some(first) = self.rows.iter().position(stays) else {
                return;
            };
            first + 1
        } else {
            // As with commands: an app whose name starts with the words stays the top hit.
            usize::from(self.rows.first().is_some_and(|r| {
                matches!(r.target, Target::App(_)) && r.title.to_lowercase().starts_with(&term)
            }))
        };
        if self.live && !self.desk.asked {
            self.desk.light = glass_sys::theme::apps_light();
        }
        self.desk.start(self.live);
        if self.live {
            let saved = settings();
            self.desk.theme = glass_sys::quick::appearance(&saved);
            self.desk.awake = get(&saved, "keep_awake").unwrap_or("off").into();
        }
        let rows = found.into_iter().map(|ask| Row {
            target: Target::Laptop(ask),
            title: title(ask),
            note: self.desk.note(ask).into(),
            stale: false,
        });
        let rows: Vec<Row> = rows.collect();
        self.rows.splice(at..at, rows);
    }
    fn laptop_notes(&mut self) {
        for row in &mut self.rows {
            if let Target::Laptop(ask) = row.target {
                row.note = self.desk.note(ask).into();
                row.stale = self.desk.failed.is_some_and(|(f, _)| same(f, ask));
            }
        }
    }
    /// What the worker brought since the last pass.
    pub(super) fn desk_poll(&mut self) -> bool {
        let changed = self.desk.poll();
        if changed {
            self.laptop_notes();
        }
        changed
    }
    /// Enter or a click on a laptop row: Spotlight stays open and shows it happen.
    pub(super) fn laptop_enter(&mut self, ask: Ask) {
        let live = self.live;
        let before = self.desk.shown(ask);
        self.desk.enter(ask, |key, value| {
            if live && let Ok(mut settings) = glass_core::shared() {
                let saved = settings.set(key, value).is_ok();
                if saved && key == "appearance" {
                    let mode = APPEARANCE.iter().position(|a| *a == value).unwrap_or(0);
                    // The shell applies it; nobody waits for the answer here.
                    request_appearance(mode, mpsc::channel().0);
                }
            }
        });
        if matches!(before, Some(Shown::Switch(_))) && self.desk.shown(ask) != before {
            let row = |r: &Row| matches!(r.target, Target::Laptop(a) if same(a, ask));
            self.flipped = self
                .rows
                .iter()
                .position(row)
                .map(|i| LAPTOP + self.slot(i) * 4);
        }
        self.laptop_notes();
    }
    /// The knob of the control at `key`: what a press shrinks.
    pub(super) fn laptop_knob(&self, key: usize) -> Option<usize> {
        let i = self.unslot((key - LAPTOP) / 4);
        let Some(Target::Laptop(ask)) = self.rows.get(i).map(|r| &r.target) else {
            return None;
        };
        Some(match self.desk.shown(*ask)? {
            Shown::Slider(_) => key + 2,
            _ => key + 1,
        })
    }
    /// Left and Right on a slider row reached with the arrows: 5 at a time.
    pub(super) fn laptop_step(&mut self, by: i16) -> bool {
        let Some(Target::Laptop(ask)) = self.rows.get(self.pick).map(|r| &r.target) else {
            return false;
        };
        let ask = *ask;
        let Some(Shown::Slider(v)) = self.desk.shown(ask) else {
            return false;
        };
        self.desk
            .slide(ask, (i16::from(v) + by * 5).clamp(0, 100) as u8);
        true
    }
    /// The control at `key` pressed, dragged or clicked at `x`. True when something moved.
    pub(super) fn laptop_control(&mut self, key: usize, x: f32, click: bool) -> bool {
        let slot = (key - LAPTOP) / 4;
        let i = self.unslot(slot);
        let Some(Target::Laptop(ask)) = self.rows.get(i).map(|r| &r.target) else {
            return false;
        };
        let ask = *ask;
        self.pick = i;
        match self.desk.shown(ask) {
            Some(Shown::Slider(_)) => {
                let v = (control::part_at(x, control_x(Shown::Slider(0)), SLIDER) * 100.).round();
                self.desk.slide(ask, v as u8);
                true
            }
            Some(_) if click => {
                self.laptop_enter(ask);
                true
            }
            _ => false,
        }
    }
    /// The action pane's one line for a laptop row.
    pub(super) fn laptop_actions(&self, ask: Ask) -> Vec<(&'static str, &'static str)> {
        match ask {
            Ask::Volume(None) | Ask::Brightness(None) => vec![],
            Ask::Volume(_) | Ask::Brightness(_) => vec![("Set", "Enter")],
            Ask::Mode(_) => vec![("Use this mode", "Enter")],
            _ => vec![("Switch", "Enter")],
        }
    }
    /// The control of the laptop row at `slot`, whose top is `y`: its node, place and area.
    /// Its own layers, above the accent bar; nothing until the state is known.
    pub(super) fn laptop_node(
        &self,
        ui: &Ui,
        t: &Theme,
        ask: Ask,
        slot: usize,
        y: u32,
        picked: bool,
    ) -> Result<Option<Control>> {
        let Some(shown) = self.desk.shown(ask) else {
            return Ok(None);
        };
        let key = LAPTOP + slot * 4;
        let (x, high) = (control_x(shown), ROW - 1);
        let (node, w, h) = match shown {
            Shown::Switch(on) => (control::switch(on, key, t, picked)?, 40, 24),
            Shown::Dot(on) => (control::dot(on, key, t, picked)?, 16, 16),
            Shown::Slider(v) => {
                let mark = match ask {
                    Ask::Volume(Some(w)) | Ask::Brightness(Some(w)) if w != v => {
                        Some(f32::from(w) / 100.)
                    }
                    _ => None,
                };
                let slider = control::slider(SLIDER, f32::from(v) / 100., key, t, picked, mark)?;
                // Its number stands left of it.
                let fg = if picked { 0xffffffff } else { t.muted };
                let number = ui.label(&format!("{v}%"), 12., 500, 40, false, fg)?;
                let holder = Node::leaf(SLIDER + 40, control::SLIDER_H, Paint::Empty)?
                    .keyed(key + 3)
                    .with_children(vec![
                        (36 - number.size().0.min(36), 6, number),
                        (40, 0, slider),
                    ])?;
                let place = [
                    x,
                    y + (high - control::SLIDER_H) / 2,
                    SLIDER,
                    control::SLIDER_H,
                ];
                return Ok(Some((x - 40, place[1], appear(holder), place)));
            }
        };
        let place = [x, y + (high - h) / 2, w, h];
        Ok(Some((x, place[1], appear(node), place)))
    }
}
/// The state arrives a few milliseconds late: it fades in.
fn appear(n: Node) -> Node {
    n.entering(Appear {
        scale: 1.,
        ms: 150.,
        ..Appear::ENTER
    })
    .leaving(QUICK)
}
/// Where a control starts in the window: it ends 12 before the row does.
fn control_x(shown: Shown) -> u32 {
    let width = match shown {
        Shown::Switch(_) => 40,
        Shown::Dot(_) => 16,
        Shown::Slider(_) => SLIDER,
    };
    14 + 408 - 12 - width
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read() -> Snapshot {
        Snapshot {
            wifi: Some(true),
            brightness: Some(60),
            volume: Some(20),
            muted: Some(false),
            ..Default::default()
        }
    }
    fn typed(q: &str) -> State {
        let mut s = sample();
        s.laptop_on = true;
        s.desk.awake = "off".into();
        s.edit(q);
        s
    }

    #[test]
    fn a_laptop_row_stands_first_and_enter_keeps_spotlight_open() {
        let mut s = typed("wifi");
        assert!(s.rows[0].target == Target::Laptop(Ask::Wifi(None)));
        assert_eq!(s.rows[0].group(), "Laptop");
        // Not read yet: nothing to flip, nothing sent.
        assert!(!s.activate(0, true));
        assert!(s.desk.sent.is_empty() && s.desk.queued.is_empty());
        s.desk.read(read());
        assert_eq!(s.desk.shown(Ask::Wifi(None)), Some(Shown::Switch(true)));
        assert!(!s.activate(0, true), "it stays open");
        assert!(s.desk.sent == [Command::Wifi(false)]);
        assert_eq!(s.desk.shown(Ask::Wifi(None)), Some(Shown::Switch(false)));
        // Enter again flips it back.
        assert!(!s.activate(0, true));
        assert!(s.desk.sent[1] == Command::Wifi(true));
        // Refused: the row says why.
        s.desk.refused(&Command::Wifi(true), Failure::Failed);
        s.laptop_notes();
        assert!(s.rows[0].stale && s.rows[0].note == "Windows didn't allow it");
    }
    #[test]
    fn nothing_is_sent_before_the_first_read() {
        // A press that beats the read waits for it (a switch whose state is known early).
        let mut s = typed("battery saver");
        let mut status = Status::default();
        status.toggles[Toggle::Saver as usize] = Some(false);
        s.desk.status = Some(status);
        s.activate(0, true);
        assert!(s.desk.sent.is_empty(), "no command before the panel read");
        // Closing right after Enter keeps it.
        s.desk.forget();
        s.desk.read(read());
        assert!(s.desk.sent == [Command::Toggle(Toggle::Saver, true)]);
    }
    #[test]
    fn a_slider_sends_a_rising_list_with_no_doubles() {
        let mut s = typed("brightness");
        s.desk.read(read());
        let x = |v: f32| (control_x(Shown::Slider(0)) + 9) as f32 + (SLIDER - 18) as f32 * v;
        let slot = s.slot(0);
        for v in [0.7, 0.7, 0.8, 1.2] {
            s.laptop_control(LAPTOP + slot * 4, x(v), false);
        }
        assert!(
            s.desk.sent
                == [
                    Command::Brightness(70),
                    Command::Brightness(80),
                    Command::Brightness(100)
                ]
        );
        s.navigated = true;
        assert!(s.laptop_step(-1));
        assert!(s.desk.sent[3] == Command::Brightness(95));
        // A number in the words is set by Enter.
        let mut s = typed("brightness 40");
        s.desk.read(read());
        assert_eq!(s.actions(), [("Set", "Enter")]);
        s.activate(0, true);
        assert!(s.desk.sent == [Command::Brightness(40)]);
    }
    #[test]
    fn keep_awake_writes_the_setting_and_never_the_toggle() {
        let mut s = typed("keep awake 1 hour");
        s.desk.read(read());
        assert!(s.rows[0].target == Target::Laptop(Ask::Awake(Awake::Hour)));
        let mut wrote = vec![];
        s.desk.enter(Ask::Awake(Awake::Hour), |k, v| {
            wrote.push(format!("{k}={v}"))
        });
        s.desk.enter(Ask::Awake(Awake::Hour), |k, v| {
            wrote.push(format!("{k}={v}"))
        });
        assert_eq!(wrote, ["keep_awake=hour", "keep_awake=off"]);
        s.desk.enter(Ask::Appearance(Some(Look::Dark)), |k, v| {
            wrote.push(format!("{k}={v}"))
        });
        assert_eq!(wrote[2], "appearance=light", "dark was on");
        assert!(s.desk.sent.is_empty());
    }
    #[test]
    fn an_app_that_starts_with_the_words_stays_first() {
        let mut s = sample();
        s.index = Arc::new(Index::named_fixture(&["Music"]));
        s.laptop_on = true;
        s.edit("mu");
        assert!(matches!(s.rows[0].target, Target::App(_)));
        assert!(s.rows[1].target == Target::Laptop(Ask::Mute(None)));
    }
    #[test]
    fn the_appearance_rows_show_the_look_that_is_on() {
        let mut s = typed("da");
        s.desk.theme = Look::Auto as usize;
        let shown = |s: &State| {
            [None, Some(Look::Dark), Some(Look::Light), Some(Look::Auto)]
                .map(|l| s.desk.shown(Ask::Appearance(l)) == Some(Shown::Switch(true)))
        };
        assert_eq!(shown(&s), [true, true, false, true], "Auto, dark now");
        let mut wrote = String::new();
        (s.desk).enter(Ask::Appearance(Some(Look::Dark)), |k, v| {
            wrote = format!("{k}={v}")
        });
        assert_eq!(wrote, "appearance=light");
        assert_eq!(shown(&s), [false, false, true, false]);
        // Dark saved, and Windows made light by hand.
        s.desk.theme = Look::Dark as usize;
        assert_eq!(shown(&s), [false, false, true, false]);
    }
    /// The switch stands under the first row, or is not there.
    fn cut_is_not_on_top(s: &State, q: &str) {
        assert!(!matches!(s.rows[0].target, Target::Laptop(_)), "{q}");
        assert_eq!(s.pick, 0, "{q}");
        if q.starts_with('b') {
            let second = &s.rows[1].target;
            assert!(*second == Target::Laptop(Ask::Bluetooth(None)), "{q}");
        }
    }
    #[test]
    fn a_few_letters_never_put_a_cut_connection_on_top() {
        for q in ["bl", "blu", "bt", "wi"] {
            cut_is_not_on_top(&typed(q), q);
        }
        for q in ["wifi", "bluetooth", "turn off bt"] {
            assert!(
                matches!(typed(q).rows[0].target, Target::Laptop(_)),
                "{q} asks for it"
            );
        }
        // Nothing to stand under: no switch.
        let mut s = sample();
        (s.laptop_on, s.pages_on) = (true, false);
        s.edit("bt");
        assert!(!s.rows.iter().any(|r| matches!(r.target, Target::Laptop(_))));
    }
    #[test]
    fn a_cut_connection_stays_off_the_top_after_the_late_answer() {
        for q in ["bl", "blu", "bt", "wi"] {
            let mut s = typed(q);
            s.accept(Found::Hits(s.revision, vec![]));
            cut_is_not_on_top(&s, q);
        }
    }
    #[test]
    fn a_flipped_switch_and_its_knob_are_known_for_their_motion() {
        let mut s = typed("wifi");
        assert_eq!(s.laptop_knob(LAPTOP + s.slot(0) * 4), None, "not read yet");
        s.desk.read(read());
        let key = LAPTOP + s.slot(0) * 4;
        assert_eq!(s.laptop_knob(key), Some(key + 1));
        s.activate(0, true);
        assert_eq!(s.flipped, Some(key));
    }
    #[test]
    fn switched_off_there_are_no_laptop_rows() {
        let mut s = sample();
        s.edit("wifi");
        assert!(!s.rows.iter().any(|r| matches!(r.target, Target::Laptop(_))));
    }
}
