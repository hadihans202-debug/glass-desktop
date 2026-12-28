//! The camera mirror before a call: a round live picture that drops from the island, a ring
//! that grows with his voice and the mic's level. Nothing is recorded; the camera runs only
//! while the card is up, and the card is kept out of screen sharing before it starts.
use super::activity_draw::{CARD_W, Hit, card_plate, wide_button};
use super::*;
use glass_sys::mirror::{Camera, SIDE, Why};

pub(crate) const PICTURE: usize = 5340;
const SOFT: usize = 5341;
pub(crate) const RING: usize = 5342;
const MIC: usize = 5343;
const TRACK: usize = 5344;
pub(crate) const LEVEL: usize = 5345;
pub(crate) const QUIET: usize = 5346;
const WHY: usize = 5347;
const PRIVATE: usize = 5348;
pub(crate) const JOIN_BUTTON: usize = 5350;
pub(crate) const EFFECTS_BUTTON: usize = 5360;
/// The picture's side in DIP.
const BIG: u32 = 180;
const BAR: u32 = 200;
/// It closes by itself after this long.
pub(crate) const LONGEST_MS: u64 = 120_000;
/// Nothing heard for this long: "Too quiet?".
const QUIET_MS: u64 = 5_000;
const HEARD: f32 = 0.02;
pub(crate) const HIDDEN_REFUSED: &str = "Windows can't hide this. Camera stays off.";

/// The order that keeps the picture from others: hide the window, check that Windows did,
/// and only then turn the camera on.
pub(crate) fn open_hidden<T>(
    hide: impl FnOnce() -> bool,
    excluded: impl FnOnce() -> bool,
    camera: impl FnOnce() -> T,
) -> Option<T> {
    (hide() && excluded()).then(camera)
}

/// The open mirror: the camera and what the card shows of it.
pub(crate) struct Mirror {
    /// The next meeting's link, for "Join".
    pub(crate) link: Option<String>,
    pub(crate) since: u64,
    heard: u64,
    pub(crate) camera: Option<Camera>,
    /// The one line instead of the picture.
    pub(crate) why: Option<&'static str>,
    pub(crate) frame: Vec<u8>,
    pub(crate) image: Option<glass_ui::LiveImage>,
    pub(crate) mic: Option<String>,
    pub(crate) quiet: bool,
    /// The first picture has faded in.
    pub(crate) shown: bool,
}
impl Mirror {
    pub(crate) fn new(link: Option<String>, now: u64) -> Self {
        Self {
            link,
            since: now,
            heard: now,
            camera: None,
            why: None,
            frame: vec![0; SIDE * SIDE * 4],
            image: None,
            mic: None,
            quiet: false,
            shown: false,
        }
    }
    /// The camera said why it cannot show: the card draws the line instead.
    pub(crate) fn failed(&mut self) -> bool {
        match self.camera.as_ref().and_then(Camera::error).map(Why::words) {
            Some(why) if self.why != Some(why) => {
                self.stop();
                self.why = Some(why);
                true
            }
            _ => false,
        }
    }
    /// The camera stops at the moment closing starts.
    pub(crate) fn stop(&mut self) {
        self.camera = None;
        self.image = None;
        // The next picture fades in again, and none is drawn before the camera gives it.
        self.shown = false;
    }
    /// Whether "Too quiet?" shows.
    pub(crate) fn hear(&mut self, level: f32, now: u64) -> bool {
        if level > HEARD {
            self.heard = now;
        }
        self.quiet = now.saturating_sub(self.heard) >= QUIET_MS;
        self.quiet
    }
    pub(crate) fn expired(&self, now: u64) -> bool {
        now.saturating_sub(self.since) >= LONGEST_MS
    }
}

/// The card: its picture's place is empty until the camera gives one.
pub(crate) fn mirror_card(ui: &Ui, s: &Settings, m: &Mirror) -> Result<(Node, Vec<Hit>)> {
    let light = s.enabled(LIGHT);
    let tone = 0xff8e8e93;
    let (fill, ink, _) = album_plate(tone, light, true);
    let (left, right) = (30, 10 + CARD_W - 20);
    let width = right - left;
    let mut c = Scene::new(rect(10, 10, CARD_W, 1000));
    let mut hits = Vec::new();
    let x = 10 + (CARD_W - BIG) / 2;
    let mut y = 28;
    let centred = |c: &mut Scene, y: u32, node: Node| -> Result<u32> {
        let (w, h) = node.size();
        c.place(10 + (CARD_W - w) / 2, y, node)?;
        Ok(h)
    };
    if let Some(why) = m.why {
        let words = ui.label(why, 14., 600, width, false, ink)?.keyed(WHY);
        y += 14 + centred(&mut c, y + 6, words)?;
    } else {
        let soft = rect(x, y, BIG, BIG);
        c.add(soft, SOFT, (ink & 0xffffff) | 0x1c000000, BIG as f32 / 2.)?;
        c.add(soft, PICTURE, 0, BIG as f32 / 2.)?;
        c.place(
            x - 4,
            y - 4,
            shape(
                rect(0, 0, BIG + 8, BIG + 8),
                0,
                (BIG + 8) as f32 / 2.,
                Some(0xaa30d158),
            )?
            .keyed(RING),
        )?;
        y += BIG + 14;
        let mic = m.mic.as_deref().unwrap_or("Microphone");
        let name = ui.label(mic, 12., 400, width, true, quiet(ink, 0xd9))?;
        y += 6 + centred(&mut c, y, name.keyed(MIC))?;
        let track = rect(10 + (CARD_W - BAR) / 2, y, BAR, 4);
        c.add(track, TRACK, (ink & 0xffffff) | 0x30000000, 2.)?;
        c.add(track, LEVEL, 0xff30d158, 2.)?;
        y += 10;
        let q = ui.label("Too quiet?", 12., 600, width, false, 0xffffb020)?;
        y += 6 + centred(&mut c, y, q.keyed(QUIET))?;
    }
    let both = m.link.is_some();
    let w = if both { (width - 8) / 2 } else { width };
    if both {
        hits.push(wide_button(
            ui,
            &mut c,
            rect(left, y, w, 36),
            JOIN_BUTTON,
            "Join",
            ink,
        )?);
    }
    hits.push(wide_button(
        ui,
        &mut c,
        rect(right - w, y, w, 36),
        EFFECTS_BUTTON,
        "Camera effects",
        ink,
    )?);
    y += 46;
    let private = ui.label(
        "Only you see this. Nothing is saved.",
        11.,
        400,
        width,
        false,
        quiet(ink, 0xd9),
    )?;
    y += 24 + centred(&mut c, y, private.keyed(PRIVATE))?;
    Ok((card_plate(s, c, y, fill, tone)?, hits))
}

#[test]
fn the_camera_starts_only_once_the_window_is_hidden() {
    let order = std::cell::RefCell::new(Vec::new());
    let said = |word: &'static str| order.borrow_mut().push(word);
    let got = open_hidden(
        || {
            said("hide");
            true
        },
        || {
            said("check");
            true
        },
        || said("camera"),
    );
    assert!(got.is_some());
    assert_eq!(*order.borrow(), ["hide", "check", "camera"]);
    for (hide, check) in [(false, true), (true, false)] {
        assert_eq!(
            open_hidden(|| hide, || check, || panic!("opened")),
            None::<()>
        );
    }
}
#[test]
fn a_second_card_window_is_hidden_again_before_any_picture() {
    let mut m = Mirror::new(None, 0);
    m.shown = true;
    m.stop();
    // Back to "not opened": the loop hides and checks the window before it binds a picture.
    assert!(m.camera.is_none() && m.why.is_none() && m.image.is_none() && !m.shown);
    let source = include_str!("preview.rs").replace("\r\n", "\n");
    let made = source.find("Popup::new(&ui, kind, content, xy, pivot, 0)?");
    let before = &source[..made.expect("the loop's new card window")];
    assert!(before[before.len() - 400..].contains("m.stop();"));
}
#[test]
fn a_quiet_mic_is_said_after_five_seconds_and_the_card_leaves_after_two_minutes() {
    let mut m = Mirror::new(None, 1000);
    assert!(!m.hear(0., 5999));
    assert!(m.hear(0., 6000));
    assert!(!m.hear(0.5, 6100));
    assert!(!m.expired(1000 + LONGEST_MS - 1));
    assert!(m.expired(1000 + LONGEST_MS));
}
#[test]
fn the_mirror_card_fits_its_words_and_buttons() -> Result<()> {
    let ui = Ui::new_proof()?;
    for light in [false, true] {
        let mut s = Settings::default();
        if light {
            s.options.insert("bar_light".into(), "1".into());
        }
        for link in [None, Some("https://example.com/j".to_string())] {
            for why in [
                None,
                Some(Why::Off),
                Some(Why::Blocked),
                Some(Why::Busy),
                Some(Why::Missing),
                Some(Why::Broken),
            ] {
                let mut m = Mirror::new(link.clone(), 0);
                m.why = why.map(Why::words);
                m.mic = Some("A microphone with a very long name that cannot fit".into());
                for scale in [100, 200] {
                    let (tree, hits) = mirror_card(&ui, &s, &m)?;
                    let host = ui.host(glass_ui::Kind::Bar, &tree, scale, false)?;
                    assert_eq!(host.layer(PICTURE).is_ok(), why.is_none());
                    assert_eq!(hits.len(), 1 + usize::from(link.is_some()));
                    let (w, h) = tree.size();
                    for (_, [x, y, bw, bh]) in hits {
                        assert!(x >= 30 && x + bw + 10 <= w && y + bh + 18 <= h);
                    }
                }
            }
        }
    }
    Ok(())
}
