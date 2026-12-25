//! The screenshot thumbnail (owner's pick: flash + thumbnail): a glass card bottom right,
//! above the Dock. Click opens its editor, drag puts the file into any app, swipe right
//! (or the x) dismisses it; on hover a Copy / Delete pill (Delete: Recycle Bin only). Never
//! activated. It is put away before a new capture starts (lib.rs).
use crate::look::{Look, rect};
use crate::sys::{self, Clip, Picture};
use glass_ui::{Event, Host, Input, Kind, Motion, Node, Paint, Ui};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use windows::core::Result;
use windows_numerics::Vector3;

pub const CARD: u32 = 200;
pub const PAD: u32 = 7;
pub const MAX_PIC: u32 = 140;
/// Transparent room around the card: the flash's 6 % growth and the swipe stay inside the
/// window, and the right room ends exactly at the screen edge.
const ROOM: u32 = 12;
const LIFE: Duration = Duration::from_secs(5);
/// Bottom of the card above the Dock (V1: pill 66 + gap 8 + 14).
const ABOVE_DOCK: u32 = 88;
pub const BODY: usize = 1;
const FLASH: usize = 5;
pub const CLOSE: usize = 6;
const PILL: usize = 7;
pub const COPY: usize = 8;
pub const DELETE: usize = 9;
const COPY_HI: usize = 10;
pub const DELETE_HI: usize = 11;
pub const COVER: usize = 12;
const COVER_HI: usize = 13;
/// Every pill button with its highlight.
const BUTTONS: [(&str, usize, usize); 3] = [
    ("Copy", COPY, COPY_HI),
    ("Cover", COVER, COVER_HI),
    ("Delete", DELETE, DELETE_HI),
];
const PILL_H: u32 = 26;

/// The hover pill (V1: 12 DIP corners, 2 DIP padding, 11.5 DIP words, 9 DIP side padding),
/// 13 DIP above the card's bottom. Returns it with its buttons' areas inside the card.
type Area = (usize, [u32; 4]);
/// `cover`: with "Cover" between the other two.
fn pill(ui: &Ui, look: &Look, card: (u32, u32), cover: bool) -> Result<(Node, Vec<Area>)> {
    let mut x = 2;
    let mut kids = vec![];
    let mut areas = vec![];
    for (word, key, hi) in BUTTONS.into_iter().filter(|b| cover || b.1 != COVER) {
        let label = ui.label(word, 11.5, 400, 80, false, look.ink())?;
        let (lw, lh) = label.size();
        let w = lw + 18;
        let button = rect(w, PILL_H - 4, 0, 11.)?.keyed(key).with_children(vec![
            (0, 0, rect(w, PILL_H - 4, look.track(), 11.)?.keyed(hi)),
            (9, (PILL_H - 4).saturating_sub(lh) / 2, label),
        ])?;
        kids.push((x, 2, button));
        areas.push((key, [x, 2, w, PILL_H - 4]));
        x += w;
    }
    let w = x + 2;
    let (px, py) = (
        (card.0.saturating_sub(w)) / 2,
        card.1.saturating_sub(13 + PILL_H),
    );
    for a in &mut areas {
        a.1[0] += px;
        a.1[1] += py;
    }
    // Over the picture, not the wallpaper: the glass tint with enough body for the words to
    // read on any screenshot (V1: the bar's own fill).
    let fill = glass_core::glass_fill(look.wash, look.tone, look.frosted);
    let node = Node::leaf(
        w,
        PILL_H,
        Paint::Rect {
            argb: (fill & 0x00ff_ffff) | pill_alpha() << 24,
            radius: (PILL_H / 2) as f32,
            border: Some(if look.light() { 0x26000000 } else { 0x40ffffff }),
        },
    )?
    .keyed(PILL)
    .with_children(kids)?;
    Ok((node, areas))
}

/// Nearly opaque when frosted, thinner as the glass clears.
fn pill_alpha() -> u32 {
    0xeb - ((0xeb - 0x60) as f32 * glass_ui::CLEAR_END * glass_ui::optical_mix()) as u32
}
#[test]
fn the_pill_thins_with_the_glass_and_reads_on_any_picture() {
    use glass_core::luminance;
    use glass_sys::tint;
    use glass_ui::over;
    let mut last = 0xff;
    for g in [0, 50, 100] {
        tint::force_liquid(Some(g));
        assert!(pill_alpha() < last, "g {g}");
        last = pill_alpha();
        for tone in [0xffeeeeee, 0xff182233] {
            let look = Look {
                wash: 0,
                frosted: false,
                tone,
            };
            let fill = glass_core::glass_fill(look.wash, look.tone, look.frosted);
            // The halo glass-ui bakes round words on glass, opposite to the ink.
            let halo =
                u32::from(glass_ui::halo_shade()) << 24 | if look.light() { 0xffffff } else { 0 };
            for picture in [0xff000000, 0xffffffff] {
                let seen = over(fill & 0xffffff | last << 24, picture);
                let back = luminance(over(halo, seen)) + 0.05;
                let ink = luminance(look.ink()) + 0.05;
                assert!(ink.max(back) / ink.min(back) >= 4.5, "g {g} {picture:x}");
            }
        }
    }
    tint::force_liquid(None);
    // 100 has the frost of the old 40 (`CLEAR_END`).
    assert_eq!(last, 180, "still a body over a picture");
}
pub fn card_size(p: &Picture) -> (u32, u32) {
    ((p.dip.0 + 2 * PAD).max(150), p.dip.1 + 2 * PAD)
}
/// "Cover" only where its editor would open: the switch, not as administrator, a still picture
/// (a clipboard shot, `None`, is one). Reads the settings file: once per card.
fn can_cover(file: Option<&std::path::Path>) -> bool {
    use glass_sys::file_tools::{Item, Tool, enabled};
    file.is_none_or(|f| Tool::Cover.fits(&[Item::new(f, false)]))
        && enabled()
        && glass_sys::lyrics_server::script::elevated() == Some(false)
}
pub fn tree(ui: &Ui, look: &Look, p: &Picture, flash: bool, cover: bool) -> Result<Node> {
    let (w, h) = card_size(p);
    let image = Node::leaf(
        p.dip.0,
        p.dip.1,
        Paint::Image {
            width: p.px.0,
            height: p.px.1,
            bgra: p.bgra.clone(),
        },
    )?;
    let hairline = Node::leaf(
        p.dip.0,
        p.dip.1,
        Paint::Rect {
            argb: 0,
            radius: 9.,
            border: Some(if look.light() { 0x30000000 } else { 0x40ffffff }),
        },
    )?;
    let mut frame = vec![(0, 0, image.keyed(3)), (0, 0, hairline.keyed(4))];
    if flash {
        frame.push((0, 0, rect(p.dip.0, p.dip.1, 0xffffffff, 9.)?.keyed(FLASH)));
    }
    let frame = rect(p.dip.0, p.dip.1, 0, 9.)?
        .continuous(true)
        .keyed(2)
        .with_children(frame)?;
    let x = ui.symbol('\u{e711}', 8., look.ink())?;
    let (xw, xh) = x.size();
    let close = look.glass(20, 20, 10., CLOSE)?.with_children(vec![(
        (20 - xw.min(20)) / 2,
        (20 - xh.min(20)) / 2,
        x,
    )])?;
    let (pill, areas) = pill(ui, look, (w, h), cover)?;
    let card = look.glass(w, h, 16., BODY)?.with_children(vec![
        ((w - p.dip.0) / 2, PAD, frame),
        (areas[0].1[0] - 2, areas[0].1[1] - 2, pill),
        (3, 3, close),
    ])?;
    Node::leaf(w + 2 * ROOM, h + 2 * ROOM, Paint::Empty)?
        .transparent()
        .with_children(vec![(ROOM, ROOM, card)])
}

pub struct Thumb<'a> {
    pub host: Host<'a>,
    pub input: Input,
    pub keys: Vec<usize>,
    /// Saved file (None while only on the clipboard).
    pub file: Option<PathBuf>,
    clip: Option<Clip>,
    base: [f32; 2],
    size: (u32, u32),
    until: Option<Instant>,
    pressed: bool,
    /// The pill button under the pointer (its highlight shown).
    lit: Option<usize>,
    swipe: Option<i32>,
    pub close_at: Option<Instant>,
    motion: Motion,
}
impl<'a> Thumb<'a> {
    pub fn new(
        ui: &'a Ui,
        look: &Look,
        picture: &Picture,
        file: Option<PathBuf>,
        clip: Option<Clip>,
        motion: Motion,
    ) -> Result<Self> {
        let flash = !motion.instant;
        let d = glass_sys::preview::display();
        let (w, h) = card_size(picture);
        // The card's own place, looked at before it is there: its tone and its rim's picture.
        let s = d.percent as f32 / 100.;
        let px = |v: u32| (v as f32 * s).round() as i32;
        let look = &look.worn(glass_ui::tone_at(
            [
                d.pixels - px(w + ROOM),
                glass_sys::preview::screen_height() as i32 - px(ABOVE_DOCK + h),
                px(w),
                px(h),
            ],
            s,
        ));
        let cover = can_cover(file.as_deref());
        let mut host = ui.host(Kind::Bar, &tree(ui, look, picture, flash, cover)?, 0, false)?;
        let (_, buttons) = pill(ui, look, (w, h), cover)?;
        let room = |(id, [x, y, w, h]): (usize, [u32; 4])| (id, [x + ROOM, y + ROOM, w, h]);
        let s = host.scale();
        let px = |v: u32| (v as f32 * s).round() as i32;
        host.place(
            [
                d.pixels - px(w + 2 * ROOM),
                glass_sys::preview::screen_height() as i32 - px(ABOVE_DOCK + h + ROOM),
            ],
            0.,
            0,
        )?;
        let mut areas = vec![(CLOSE, [ROOM + 3, ROOM + 3, 20, 20])];
        areas.extend(buttons.into_iter().map(room));
        areas.push((BODY, [ROOM, ROOM, w, h]));
        host.regions(&areas)?;
        let keys: Vec<usize> = areas.iter().map(|a| a.0).collect();
        let base = host.layer(BODY)?.Offset()?;
        let lights = BUTTONS.iter().filter(|b| keys.contains(&b.1)).map(|b| b.2);
        for key in [CLOSE, PILL].into_iter().chain(lights) {
            host.seed(key, 1., 0.)?;
        }
        if flash {
            // A white flash fades while the picture settles into the corner (V1: 260 / 500 ms).
            host.seed(FLASH, 1., 0.85)?;
            crate::hud::spring(
                host.layer(FLASH)?,
                "Opacity",
                0.,
                Motion {
                    preset: glass_ui::Preset::Gentle,
                    ..motion
                },
            )?;
        }
        if !motion.instant {
            let grow = if motion.fade { 1. } else { 1.06 };
            host.seed(BODY, grow, if motion.fade { 0. } else { 1. })?;
            let mut t = host.anchored(BODY, [1., 1.])?;
            t.target([base.X, base.Y], [1., 1.], motion)?;
            if motion.fade {
                t.opacity(1., motion)?;
            }
        }
        host.show_inactive()?;
        Ok(Self {
            host,
            input: Input::default(),
            keys,
            lit: None,
            file,
            clip,
            base: [base.X, base.Y],
            size: (w, h),
            until: Some(Instant::now() + LIFE),
            pressed: false,
            swipe: None,
            close_at: None,
            motion,
        })
    }
    pub fn leaving(&self) -> bool {
        self.close_at.is_some()
    }
    /// The saved file; a clipboard-only shot is saved first, where V1 saves it.
    fn saved(&mut self) -> Option<PathBuf> {
        if self.file.is_none()
            && let Some(file) = self.clip.as_ref().and_then(sys::save_clip)
        {
            self.attach(file);
        }
        self.file.clone()
    }
    pub fn attach(&mut self, file: PathBuf) {
        self.file = Some(file);
        self.clip = None;
    }
    pub fn dismiss(&mut self) -> Result<()> {
        if self.leaving() {
            return Ok(());
        }
        self.until = None;
        let mut t = self.host.anchored(BODY, [1., 1.])?;
        if !self.motion.fade && !self.motion.instant {
            t.target(self.base, [0.95, 0.95], self.motion)?;
        }
        t.opacity(0., self.motion)?;
        self.close_at = Some(Instant::now() + Duration::from_millis(240));
        Ok(())
    }
    fn fly(&mut self) -> Result<()> {
        self.until = None;
        let s = self.host.scale();
        let mut t = self.host.anchored(BODY, [1., 1.])?;
        let far = self.base[0] + ((self.size.0 + 2 * ROOM) as f32 * s);
        t.target([far, self.base[1]], [1., 1.], self.motion)?;
        t.opacity(0., self.motion)?;
        self.close_at = Some(Instant::now() + Duration::from_millis(220));
        Ok(())
    }
    /// Returns false once it should be dropped.
    pub fn event(&mut self, ev: Option<Event>) -> Result<bool> {
        let now = Instant::now();
        if self.close_at.is_some_and(|t| now >= t) {
            return Ok(false);
        }
        if self.leaving() {
            return Ok(true);
        }
        let s = self.host.scale();
        match ev {
            Some(Event::Hover(id)) => {
                self.until = if id.is_some() {
                    None
                } else {
                    Some(now + Duration::from_secs(3))
                };
                let on = if id.is_some() { 1. } else { 0. };
                for key in [CLOSE, PILL] {
                    self.host
                        .anchored(key, [0.5, 0.5])?
                        .opacity(on, self.motion)?;
                }
                let lit = id.filter(|i| [COPY, COVER, DELETE].contains(i));
                if lit != self.lit {
                    for (_, key, hi) in BUTTONS {
                        if !self.keys.contains(&key) {
                            continue;
                        }
                        let to = if lit == Some(key) { 1. } else { 0. };
                        self.host
                            .anchored(hi, [0.5, 0.5])?
                            .opacity(to, self.motion)?;
                    }
                    self.lit = lit;
                }
            }
            Some(Event::Press(BODY)) => self.pressed = true,
            Some(Event::Drag(BODY, dx, dy)) if self.pressed || self.swipe.is_some() => {
                let decided = dx.abs().max(dy.abs()) as f32 >= 6. * s;
                if self.swipe.is_none() && !decided {
                    return Ok(true);
                }
                if self.swipe.is_none() && !(dx > 0 && dx > 2 * dy.abs()) {
                    // Any way but rightwards: the file goes out to another app.
                    self.pressed = false;
                    if let Some(f) = self.saved() {
                        self.host.layer(BODY)?.SetOpacity(0.5)?;
                        let dropped = sys::drag_out(self.host.hwnd(), &f);
                        self.host.layer(BODY)?.SetOpacity(1.)?;
                        if dropped {
                            self.dismiss()?;
                        } else {
                            self.until = Some(now + LIFE);
                        }
                    }
                    return Ok(true);
                }
                // Rightwards: the card follows the pointer 1:1 and fades.
                self.swipe = Some(dx.max(0));
                let layer = self.host.layer(BODY)?;
                layer.StopAnimation(windows::core::h!("Offset.X"))?;
                layer.StopAnimation(windows::core::h!("Offset.Y"))?;
                layer.StopAnimation(windows::core::h!("Opacity"))?;
                layer.SetOffset(Vector3::new(
                    self.base[0] + dx.max(0) as f32,
                    self.base[1],
                    0.,
                ))?;
                layer.SetOpacity((1. - dx.max(0) as f32 / s / 200.).max(0.15))?;
            }
            Some(Event::Release(_) | Event::Cancel) => {
                self.pressed = false;
                if let Some(dx) = self.swipe.take() {
                    if dx as f32 / s > 60. {
                        self.fly()?;
                    } else {
                        let mut t = self.host.anchored(BODY, [1., 1.])?;
                        t.target(
                            self.base,
                            [1., 1.],
                            Motion {
                                preset: glass_ui::Preset::Bouncy,
                                ..self.motion
                            },
                        )?;
                        t.opacity(1., self.motion)?;
                        self.until = Some(now + LIFE);
                    }
                }
            }
            Some(Event::Activate(CLOSE)) => self.dismiss()?,
            // V1: the picture and its file go to the clipboard; the card leaves.
            Some(Event::Activate(COPY)) => {
                // The card stays when nothing was copied, so it can be tried again.
                if self
                    .saved()
                    .is_some_and(|f| sys::copy_out(self.host.hwnd(), &f))
                {
                    self.dismiss()?;
                }
            }
            // The card stays when saving or opening failed; the covered copy makes its own card.
            Some(Event::Activate(COVER)) => {
                if self
                    .saved()
                    .is_some_and(|f| glass_sys::file_tools::cover::open(&f).is_ok())
                {
                    self.dismiss()?;
                }
            }
            // To the Recycle Bin only (it can be put back); a clipboard-only shot has no file.
            Some(Event::Activate(DELETE)) => {
                if let Some(f) = &self.file {
                    let since = glass_sys::live::filetime_now();
                    // V1: "Screenshot moved to the Trash · Undo" on the island.
                    if sys::recycle(self.host.hwnd(), f) && f.is_absolute() {
                        glass_sys::live::confirm("shot", 1, vec![f.clone()], since);
                    }
                }
                self.dismiss()?;
            }
            Some(Event::Activate(BODY)) => {
                self.pressed = false;
                if let Some(f) = self.saved() {
                    sys::edit(&f);
                }
                self.dismiss()?;
            }
            _ => {}
        }
        if self.until.is_some_and(|t| now >= t) {
            self.dismiss()?;
        }
        Ok(true)
    }
    pub fn wait(&self) -> Duration {
        let now = Instant::now();
        [self.until, self.close_at]
            .into_iter()
            .flatten()
            .map(|t| t.saturating_duration_since(now))
            .min()
            .unwrap_or(Duration::from_secs(60))
    }
}

/// A synthetic "captured" window for pictures and the frame test: never a real screen.
pub fn synthetic() -> Picture {
    let (w, h) = (480u32, 300u32);
    let mut bgra = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let rgb: u32 = match (x, y) {
                (_, 0..28) => 0xe9ebf0,
                (16..92, y) if y > 44 && (y - 44) % 22 < 10 => 0xd5d8df,
                (0..110, _) => 0xf3f4f7,
                (130..460, 44..120) => {
                    let t = (x - 130) as f32 / 330.;
                    let r = (64. + 120. * t) as u32;
                    (r << 16) | (0x7a << 8) | 0xe6
                }
                (130..400, 140..150) | (130..440, 160..170) | (130..360, 180..190) => 0xc9ccd4,
                (130..280, 210..280) => 0xffb35c,
                (300..460, 210..280) => 0x4fc38a,
                _ => 0xffffff,
            };
            let i = ((y * w + x) * 4) as usize;
            bgra[i..i + 4].copy_from_slice(&[rgb as u8, (rgb >> 8) as u8, (rgb >> 16) as u8, 255]);
        }
    }
    let dip = crate::logic::fit(w, h, CARD - 2 * PAD, MAX_PIC);
    // Downscale to 2x the DIP size by nearest sample (enough for a flat synthetic picture).
    let px = (dip.0 * 2, dip.1 * 2);
    let mut out = vec![0u8; (px.0 * px.1 * 4) as usize];
    for y in 0..px.1 {
        for x in 0..px.0 {
            let (sx, sy) = (x * w / px.0, y * h / px.1);
            let (i, o) = (((sy * w + sx) * 4) as usize, ((y * px.0 + x) * 4) as usize);
            out[o..o + 4].copy_from_slice(&bgra[i..i + 4]);
        }
    }
    Picture {
        dip,
        px,
        bgra: out.into(),
    }
}

#[test]
fn card_geometry() {
    let p = synthetic();
    assert_eq!(p.dip, (186, 116));
    assert_eq!(card_size(&p), (200, 130), "200 DIP wide, 7 DIP padding");
    let tall = Picture {
        dip: crate::logic::fit(400, 1600, CARD - 2 * PAD, MAX_PIC),
        px: (2, 2),
        bgra: vec![0; 16].into(),
    };
    assert_eq!(tall.dip.1, MAX_PIC);
    assert_eq!(
        card_size(&tall).0,
        150,
        "narrow pictures keep a 150 DIP card"
    );
}
#[test]
fn three_buttons_fit_the_narrowest_card() -> Result<()> {
    let ui = Ui::new_proof()?;
    let look = Look {
        wash: 0,
        frosted: false,
        tone: 0xff182233,
    };
    for (cover, want) in [
        (true, vec![COPY, COVER, DELETE]),
        (false, vec![COPY, DELETE]),
    ] {
        let (node, areas) = pill(&ui, &look, (150, 80), cover)?;
        assert!(node.size().0 <= 150, "{} wide", node.size().0);
        assert_eq!(areas.iter().map(|a| a.0).collect::<Vec<_>>(), want);
        assert!(areas.windows(2).all(|a| a[0].1[0] + a[0].1[2] <= a[1].1[0]));
        assert!(areas.iter().all(|(_, [x, _, w, _])| x + w <= 150));
    }
    Ok(())
}
#[test]
fn cover_is_offered_on_still_pictures_only() {
    let path = std::path::Path::new;
    assert!(!can_cover(Some(path(r"C:\x\a.gif"))));
    assert!(!can_cover(Some(path(r"C:\x\a.mp4"))));
}
