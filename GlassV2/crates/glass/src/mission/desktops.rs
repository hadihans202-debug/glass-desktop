use super::*;
use glass_ui::{Node, Paint, Role};
use layout::rect;
use sys::desktops::Strip;

const FIRST: usize = 100;
const ADD: usize = 300;
/// The selection ring: one keyed pill that glides to the current desktop.
const PILL: usize = 99;
/// Mini bodies, keyed by desktop and selected state so a switch crossfades them.
const BODY: usize = 400;
/// A button's hover light is keyed this far above the button.
pub(super) const LIGHT: usize = 600;
#[derive(Clone, Default)]
pub(super) struct Ribbon {
    live: Option<Strip>,
    offset: usize,
    count: usize,
    current: usize,
}
impl Ribbon {
    pub fn fixture() -> Self {
        Self {
            count: 3,
            ..Default::default()
        }
    }
    pub fn sync(&mut self, source: Option<Strip>) {
        let count = source.as_ref().map_or(0, Strip::count);
        let current = source.as_ref().map_or(0, |s| s.current);
        if self.count != count || current != self.current {
            self.offset = current.saturating_sub(1)
        }
        self.count = count;
        self.current = current;
        self.live = source;
    }
    pub fn enabled(&self) -> bool {
        self.count > 0
    }
    pub fn scroll(&mut self, d: i16) {
        self.offset = if d > 0 {
            self.offset.saturating_sub(1)
        } else {
            (self.offset + 1).min(self.count.saturating_sub(1))
        };
    }
    pub fn is_button(id: usize) -> bool {
        (FIRST..=ADD).contains(&id)
    }
    /// True when a move to the desktop of button `id` was taken on.
    pub fn drop_app(&self, m: &sys::moves::Mover, host: &Host, app: &AppWindow, id: usize) -> bool {
        (FIRST..ADD).contains(&id)
            && self
                .live
                .as_ref()
                .is_some_and(|l| m.request(app, host.hwnd(), &l.ids, l.current, id - FIRST))
    }
    /// A click on a button; true: close the overview now. Nothing is sent here: `picked` says
    /// what to switch to once the overview is gone.
    pub fn choose(&mut self, id: usize, fixture: bool) -> bool {
        let index = self.index(id);
        if index > self.count {
            return false;
        }
        if index == self.current {
            // Clicking the desktop you are on closes the overview.
            return !fixture;
        }
        if fixture {
            if index == self.count && self.count < 128 {
                self.count += 1
            }
            if index < self.count {
                self.current = index;
                self.offset = index.saturating_sub(1);
            }
            return false;
        }
        self.live.is_some()
    }
    /// The switch a click asks for: the strip and the desktop's place in it (`count` for New).
    pub fn picked(&self, id: usize) -> Option<(Strip, usize)> {
        let index = self.index(id);
        if index == self.current || index > self.count {
            return None;
        }
        self.live.clone().map(|s| (s, index))
    }
    fn index(&self, id: usize) -> usize {
        if id == ADD { self.count } else { id - FIRST }
    }
    pub fn is_current(&self, id: usize) -> bool {
        id == FIRST + self.current
    }
    fn mini(&self, index: usize, screen: [i32; 2]) -> Result<Node> {
        let selected = self.current == index;
        let mut cards = vec![];
        let mut add = |[x, y, w, h]: [u32; 4]| -> Result<()> {
            let x = 4 + (x.min(930) * 76 / 1000);
            let y = 4 + (y.min(890) * 40 / 1000);
            let w = (w * 76 / 1000).max(4).min(82 - x);
            let h = (h * 40 / 1000).max(3).min(46 - y);
            cards.push((x, y, rect(w, h, 0xaed7e9ff, 3., Some(0xb1ffffff))?));
            Ok(())
        };
        if let Some(live) = &self.live {
            for item in live
                .windows
                .iter()
                .rev()
                .filter(|w| w.desktop == index && w.screen == screen)
            {
                add(item.bounds)?
            }
        } else {
            for i in 0..(index as u32 % 3 + 1) {
                add([60 + i * 180, 80 + i * 108, 510, 545])?;
            }
        }
        Ok(rect(
            86,
            50,
            if selected { 0xcc3672ac } else { 0xb8304668 },
            9.,
            Some(if selected { 0xffffffff } else { 0x63ffffff }),
        )?
        .keyed(BODY + index * 2 + usize::from(selected))
        .entering(glass_ui::Appear {
            scale: 1.,
            ..glass_ui::Appear::ENTER
        })
        .with_children(cards)?)
    }
    pub fn draw(
        &self,
        ui: &Ui,
        width: u32,
        screen: [i32; 2],
        // Carry the hover lights: not in a still picture, which has no layer to clear them.
        lights: bool,
        keys: &mut Vec<usize>,
    ) -> Result<(u32, u32, Node)> {
        let left = if width >= 900 { 230 } else { 20 };
        let room = width - left - (width / 3).min(340) - 46;
        let visible = ((room - 60) / 98).max(1).min(self.count as u32);
        let start = self.offset.min(self.count.saturating_sub(visible as usize));
        let extent = visible * 98 + 60;
        let mut layers = vec![];
        if let Some(i) = self
            .current
            .checked_sub(start)
            .filter(|i| *i < visible as usize)
        {
            let ring = rect(90, 54, 0x302882df, 11., Some(0xff93caff))?.keyed(PILL);
            layers.push((i as u32 * 98 + 2, 0, ring));
        }
        for i in 0..visible {
            let index = start + i as usize;
            let id = FIRST + index;
            let text = format!("Desktop {}", index + 1);
            let tile = self.mini(index, screen)?;
            let caption = ui.label(&text, 11., 550, 94, false, 0xffffffff)?;
            let item = Node::leaf(94, 76, Paint::Empty)?
                .keyed(id)
                .accessible(&text, Role::Button)
                .with_children(vec![
                    ((94 - tile.size().0) / 2, (54 - tile.size().1) / 2, tile),
                    ((94 - caption.size().0) / 2, 57, caption),
                ])?;
            if lights {
                // Behind the mini desktop, where the ring sits.
                layers.push((i * 98 + 2, 0, light(90, 54, 11., id)?));
            }
            layers.push((i * 98, 0, item));
            keys.push(id);
        }
        let mut dashes = vec![];
        if lights {
            dashes.push((0, 0, light(50, 50, 10., ADD)?));
        }
        for i in 0..5 {
            for y in [0, 49] {
                dashes.push((6 + i * 9, y, rect(5, 1, 0xb0ffffff, 0., None)?))
            }
            for x in [0, 49] {
                dashes.push((x, 6 + i * 9, rect(1, 5, 0xb0ffffff, 0., None)?))
            }
        }
        dashes.push((16, 24, rect(18, 2, 0xffffffff, 1., None)?));
        dashes.push((24, 16, rect(2, 18, 0xffffffff, 1., None)?));
        layers.push((
            visible * 98 + 4,
            2,
            rect(50, 50, 0x24293d5a, 10., None)?
                .keyed(ADD)
                .accessible("New desktop", Role::Button)
                .with_children(dashes)?,
        ));
        keys.push(ADD);
        Ok((
            left + (room - extent) / 2,
            16,
            Node::leaf(extent, 76, Paint::Empty)?
                .keyed(11)
                .with_children(layers)?,
        ))
    }
}

/// The window tiles' lit card, clear until the pointer is on the button (`Pane::light`).
fn light(w: u32, h: u32, r: f32, id: usize) -> Result<Node> {
    Ok(rect(w, h, 0xa53374bf, r, Some(0xffa3d7ff))?
        .keyed(id + LIGHT)
        .entering(glass_ui::Appear::NONE))
}

#[test]
fn strip_resets_when_shell_cannot_verify_order() {
    let mut model = Ribbon::fixture();
    model.scroll(-1);
    assert_eq!(model.offset, 1);
    model.sync(None);
    assert!(!model.enabled());
    assert_eq!(model.offset, 0)
}

#[test]
fn clicking_the_current_desktop_closes_the_overview() {
    let mut ribbon = Ribbon::fixture();
    assert!(ribbon.choose(FIRST, false), "desktop 1 is current");
    assert!(ribbon.picked(FIRST).is_none(), "and nothing is switched");
    assert!(!ribbon.choose(FIRST, true), "the fixture stays open");
}

#[test]
fn another_desktop_and_new_are_picked_for_after_the_close() {
    let mut ribbon = Ribbon::default();
    ribbon.sync(Some(Strip {
        ids: vec![Default::default(); 3],
        current: 1,
        windows: vec![],
    }));
    for (id, index) in [(FIRST, 0), (FIRST + 2, 2), (ADD, 3)] {
        assert!(ribbon.choose(id, false), "closes");
        assert_eq!(ribbon.picked(id).map(|p| p.1), Some(index));
    }
    assert!(!ribbon.choose(FIRST + 7, false) && ribbon.picked(FIRST + 7).is_none());
}
