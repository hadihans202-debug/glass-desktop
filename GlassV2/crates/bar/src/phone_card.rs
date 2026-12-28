//! "Send a file to your phone": the code to scan under the island. The card owns the server,
//! so a card that goes closes the port. Nothing of it is saved or logged.
use super::activity_draw::{CARD_W, Hit, card_plate, wide_button, wrap};
use super::*;
use glass_sys::phone_send::{Server, State, Why};

pub(crate) const CANCEL: usize = 5500;
const CODE: usize = 5510;
pub(crate) const TICK: usize = 5511;
const RING: usize = 5512;
const WORDS: usize = 5520;
/// The code's side in DIP (drawn at twice that).
const SIDE: u32 = 176;
/// The server ends by itself after this long (the ring shows it).
const LIFE_MS: u64 = 180_000;
/// No phone by then: say where Windows may be holding it back.
const HINT_MS: u64 = 40_000;
/// "Sent" and "The link ran out" stay this long.
const DONE_MS: u64 = 2_000;

/// The open card.
pub(crate) struct Phone {
    server: std::result::Result<Server, Why>,
    name: String,
    size: u64,
    pub(crate) since: u64,
    done_at: Option<u64>,
}
impl Phone {
    /// Starts to listen (only now, on his click). Blocks briefly for the network check.
    pub(crate) fn start(
        file: &std::path::Path,
        now: u64,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        Self {
            server: Server::start(file, wake),
            name: file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            size: std::fs::metadata(file).map_or(0, |m| m.len()),
            since: now,
            done_at: None,
        }
    }
    pub(crate) fn view(&self, now: u64) -> View<'_> {
        let state = self.server.as_ref().map(Server::state).map_err(|why| *why);
        View {
            url: self.server.as_ref().map_or("", Server::url),
            name: &self.name,
            size: self.size,
            state,
            hint: state == Ok(State::Waiting) && now >= self.since + HINT_MS,
        }
    }
    /// Whether the card has had its time: its last words were seen.
    pub(crate) fn over(&mut self, now: u64) -> bool {
        match self.server.as_ref().map(Server::state) {
            Ok(State::Sent | State::Ended) => now >= *self.done_at.get_or_insert(now) + DONE_MS,
            _ => false,
        }
    }
    /// The next moment the card changes by itself (the server wakes for the rest).
    pub(crate) fn next(&self, now: u64) -> Option<u64> {
        [
            self.done_at.map(|t| t + DONE_MS),
            self.server.is_ok().then_some(self.since + HINT_MS),
        ]
        .into_iter()
        .flatten()
        .find(|&t| t > now)
    }
}

/// What the card draws.
pub(crate) struct View<'a> {
    url: &'a str,
    name: &'a str,
    size: u64,
    state: std::result::Result<State, Why>,
    hint: bool,
}
impl View<'_> {
    /// What a redraw is for.
    pub(crate) fn key(&self) -> (std::result::Result<State, Why>, bool) {
        (self.state, self.hint)
    }
}

pub(crate) fn card(ui: &Ui, s: &Settings, v: &View) -> Result<(Node, Vec<Hit>)> {
    let light = s.enabled(LIGHT);
    let tone = glass_sys::tint::hue(0xff0a84ff, 0xff8e8e93);
    let (fill, ink, _) = album_plate(tone, light, true);
    let (left, right) = (30, 10 + CARD_W - 20);
    let room = right - left;
    let mut c = Scene::new(rect(10, 10, CARD_W, 1000));
    let title = ui.label("Send to your phone", 14., 600, room - 36, false, ink)?;
    c.centered(rect(left, 28, title.size().0, 22), title.keyed(WORDS))?;
    let mut y = 58;
    let middle = |ui: &Ui,
                  c: &mut Scene,
                  y: u32,
                  text: &str,
                  size: f32,
                  color: u32,
                  id: usize|
     -> Result<u32> {
        let mut y = y;
        for (i, line) in wrap(ui, text, room, 3, color)?.iter().enumerate() {
            let n = ui.label(line, size, 500, room, false, color)?;
            let (w, h) = n.size();
            c.place(left + room.saturating_sub(w) / 2, y, n.keyed(id + i))?;
            y += h + 2;
        }
        Ok(y)
    };
    match v.state {
        Ok(State::Waiting | State::Sending) => {
            c.centered(
                rect(right - 24, 26, 24, 24),
                Node::leaf(24, 24, Paint::Empty)?.keyed(RING),
            )?;
            let code = glass_sys::phone_qr::encode(v.url).ok_or("no code for the link")?;
            let px = SIDE * 2;
            let picture = Node::leaf(
                SIDE,
                SIDE,
                Paint::Image {
                    width: px,
                    height: px,
                    bgra: code.picture(px).into(),
                },
            )?;
            c.place(left + room.saturating_sub(SIDE) / 2, y, picture.keyed(CODE))?;
            y += SIDE + 10;
            let say = if v.state == Ok(State::Sending) {
                "Sending\u{2026}"
            } else {
                "Scan with your phone, same Wi-Fi"
            };
            y = middle(ui, &mut c, y, say, 13., ink, WORDS + 1)?;
        }
        Ok(State::Sent) => {
            let tick = glyph(ui, '\u{e73e}', 44., glass_sys::tint::hue(0xff30d158, ink))?;
            c.centered(rect(left, y, room, 80), tick.keyed(TICK))?;
            y = middle(ui, &mut c, y + 84, "Sent", 15., ink, WORDS + 1)?;
        }
        Ok(State::Ended) => {
            y = middle(ui, &mut c, y, "The link ran out", 13., ink, WORDS + 1)?;
        }
        Err(why) => {
            let say = match why {
                Why::NotPrivate => "Set this Wi-Fi to Private. Nothing was opened.",
                Why::NoNetwork => "Not connected to Wi-Fi or a cable.",
                Why::Failed => "Sending could not start.",
            };
            y = middle(ui, &mut c, y, say, 13., ink, WORDS + 1)?;
        }
    }
    let soft = quiet(ink, 180);
    let size = glass_sys::live::size(v.size as f64);
    let file = format!("{} \u{b7} {size}", glass_sys::live::short(v.name, 30));
    y = middle(ui, &mut c, y + 4, &file, 12., soft, WORDS + 4)?;
    if v.hint {
        let say = "Phone not connecting? Allow Glass for private networks in Windows Security, \
                   Firewall.";
        y = middle(ui, &mut c, y + 4, say, 12., ink, WORDS + 7)?;
    }
    y += 10;
    let close = match v.state {
        Ok(State::Waiting | State::Sending) => "Cancel",
        _ => "Close",
    };
    let r = rect(left - 10, y, room + 20, 40);
    let hit = wide_button(ui, &mut c, r, CANCEL, close, ink)?;
    Ok((card_plate(s, c, y + 40 + 22, fill, tone)?, vec![hit]))
}

/// Its ring runs out with the link.
pub(crate) fn ring(
    host: &glass_ui::Host,
    since: u64,
    now: u64,
    motion: glass_ui::Motion,
) -> Result<()> {
    if host.layer(RING).is_err() {
        return Ok(());
    }
    let left = (since + LIFE_MS).saturating_sub(now);
    let ring = |progress, ms| glass_ui::Ring {
        progress,
        argb: 0xff0a_84ff,
        width: 2.,
        ms,
        curve: glass_ui::Curve::Linear,
    };
    host.ring(RING, ring(left as f32 / LIFE_MS as f32, 0.), motion)?;
    Ok(host.ring(RING, ring(0., left as f32), motion)?)
}

#[test]
fn the_phone_card_shows_the_code_or_why_not() -> Result<()> {
    let ui = Ui::new_proof()?;
    let s = Settings::default();
    let views = [
        Ok(State::Waiting),
        Ok(State::Sending),
        Ok(State::Sent),
        Err(Why::NotPrivate),
        Err(Why::NoNetwork),
        Err(Why::Failed),
    ];
    for state in views {
        let view = View {
            url: "http://192.168.1.20:50000/0123456789abcdef0123456789abcdef",
            name: "a very long name of a holiday picture from the summer.jpg",
            size: 3_000_000,
            state,
            hint: state == Ok(State::Waiting),
        };
        let (card, hits) = card(&ui, &s, &view)?;
        assert_eq!(hits.len(), 1);
        let (_, [x, y, w, h]) = hits[0];
        assert!(x + w < card.size().0 && y + h < card.size().1);
        let host = ui.host(glass_ui::Kind::Bar, &card, 200, false)?;
        let waiting = matches!(state, Ok(State::Waiting | State::Sending));
        assert_eq!(host.layer(CODE).is_ok(), waiting);
    }
    Ok(())
}
