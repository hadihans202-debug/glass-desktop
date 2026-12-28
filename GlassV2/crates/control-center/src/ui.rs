//! Static geometry for one panel snapshot. Dynamic values stay out of diagnostics.
use crate::{
    calendar::Date,
    grid::{Edit, Tile},
};
use glass_ui::{Material, Node, Paint, Role, Ui};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub const SHELL: usize = 800;
/// Key base of the panel's shadow and glass plate (plus 8 x panel height + part).
const SHADOW: usize = 1 << 24;
pub const WIDTH: u32 = 340;
pub const OUTER: u32 = 18;
pub const BLUE: u32 = 0xff0764c4;
pub const GREEN: u32 = 0xff087843;
/// Focus (owner 2026-12-20: purple; V1 IconColors.Purple, its deeper shade so white reads).
pub const PURPLE: u32 = 0xff9b3fcc;
/// Bluetooth: macOS indigo.
pub const INDIGO: u32 = 0xff5856d6;
/// Each switch's own colour when on (V1 IconColors, deeper shades: a white glyph reads on all
/// but yellow, which takes dark ink via [`on_ink`]).
pub const TEAL: u32 = 0xff0a7d86;
pub const ORANGE: u32 = 0xffc25000;
pub const RED: u32 = 0xffd70022;
pub const PINK: u32 = 0xffc8104a;
pub const SKY: u32 = 0xff0b6fa0;
pub const SEA: u32 = 0xff1f7a52;
pub const BROWN: u32 = 0xff86623c;
pub const YELLOW: u32 = 0xffd6a400;
/// The quick actions' own colours (V1 Buttons): Appearance, Keyboard light, Screenshot, Cast.
pub const SLATE: u32 = 0xff56688a;
pub const MAGENTA: u32 = 0xffa0309a;
pub const OLIVE: u32 = 0xff5f7a1a;
pub const NAVY: u32 = 0xff23408e;
/// Glyph ink on a coloured disc: dark on yellow (V1 SegInk), white on the rest.
pub fn on_ink(color: u32) -> u32 {
    // The dark theme's ink fills the discs there with "Colourful icons" off.
    if color == YELLOW || color == 0xfffafbff {
        0xff1c1d23
    } else {
        0xffffffff
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Center,
    Wifi,
    Bluetooth,
    Sound,
    Battery,
    Display,
    Power,
    Studio,
    Focus,
    Buttons,
    Calendar,
    Apps,
    /// Under the bar's logo (V1 LogoMenu): card, meters, quick tiles, recent, power.
    Logo,
    Recent,
    /// Restart / Shut Down / Log Out, asked once more ([`crate::state::State::confirm`]).
    Confirm,
    /// The tray chevron's "More icons".
    Tray,
    /// A new secured network's password ([`crate::state::State::join`]).
    Join,
    /// A right click on the app's name in the bar: the glass while that app is in front
    /// ([`crate::state::State::open_app_glass`]).
    AppGlass,
}
/// Focus modes (V1 Focus.cs): the setting key and its row. "dnd" is saved as `dnd=1`.
pub const FOCUS_MODES: [(&str, &str); 4] = [
    ("dnd", "Do Not Disturb"),
    ("work", "Work"),
    ("gaming", "Gaming"),
    ("sleep", "Sleep"),
];
/// The logo menu's quick tiles and recent items (opened through the controls queue).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Launch {
    Settings(Page),
    Picker,
    Store,
    Updates,
    Tasks,
    About,
    Glass,
    ForceQuit,
    Recent(usize),
    Storage,
    RevealFile,
    CopyPath,
    SelectedFile,
    /// Bring the Control Center's player to the front.
    Player,
    /// Join the meeting of the calendar page's event (by index).
    Join(usize),
    /// V1's Screenshot and Cast chips (Windows' own keys, sent once the CC has closed).
    Shot(glass_sys::quick::Shot),
    /// Cast (Win+K), or Project (Win+P) when true.
    Cast(bool),
    /// Spotlight on the hotspot's covered QR card.
    HotspotQr,
    /// The island's camera mirror.
    Mirror,
    /// The teleprompter's strip, or its script when there is none yet.
    Prompter,
    /// Windows' own warmth slider, until it has been set once.
    NightLight,
}
impl Page {
    pub fn name(self) -> &'static str {
        match self {
            Self::Center => "Control Center",
            Self::Wifi => "Wi-Fi",
            Self::Bluetooth => "Bluetooth",
            Self::Sound => "Sound",
            Self::Battery => "Battery",
            Self::Display => "Display",
            Self::Power => "Power Mode",
            Self::Studio => "Studio Effects",
            Self::Focus => "Focus",
            Self::Buttons => "Quick actions",
            Self::Calendar => "Calendar",
            Self::Apps => "App menus",
            Self::Logo => "Glass",
            Self::Recent => "Recent",
            Self::Confirm => "Are you sure?",
            Self::Tray => "More icons",
            Self::Join => "Join network",
            Self::AppGlass => "Glass over an app",
        }
    }
    pub fn source(self) -> Option<Tile> {
        Some(match self {
            Self::Wifi | Self::Bluetooth | Self::Join => Tile::Connections,
            Self::Battery => Tile::Battery,
            Self::Display => Tile::Display,
            Self::Sound => Tile::Sound,
            Self::Studio => Tile::Studio,
            Self::Power => Tile::Power,
            Self::Focus => Tile::Focus,
            Self::Buttons => Tile::Buttons,
            _ => return None,
        })
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Sound,
    Display,
    Glass,
    /// The default microphone, on the Sound page.
    Mic,
    App(usize),
    /// Night light's warmth, on the Display page.
    Warmth,
}
#[derive(Clone, Copy)]
pub enum Action {
    Essentials,
    Gauge(usize),
    FileOptions(usize),
    Open(Page),
    Back,
    Close,
    Edit,
    Pick(Tile),
    Change(Tile, Edit),
    Level(Level),
    Wifi,
    Bluetooth,
    Mute,
    AppMute(usize),
    /// Only this app (by its row) makes sound, or all again.
    Only(usize),
    KeyPreview(usize),
    KeySettings,
    KeyColor(bool),
    Mic,
    Plans,
    Plan(usize),
    Studio(usize),
    /// One choice inside an effect: (effect, place in `State::studio_levels`).
    StudioLevel(usize, usize),
    /// The Display page's refresh rate, HDR switch and scale.
    Rate(u32),
    Hdr,
    Scale(u16),
    /// A network by its row's number ([`crate::links::Links::slot`]).
    Network(usize),
    /// The join page: join with the typed password; show or hide it.
    Join,
    Reveal,
    /// Fold or unfold the Wi-Fi page's network tools; run one.
    Tools,
    Tool(glass_sys::controls::Tool),
    /// A Bluetooth device by its row's number.
    Device(usize),
    Scan,
    Media(usize),
    /// A Control Center switch backed by a Windows setting.
    Toggle(glass_sys::controls::Toggle),
    FocusMode(usize),
    FocusTimer(usize),
    FocusApps(usize),
    FocusAllow(usize),
    FocusMore(bool),
    /// Presenter mode on or off (Glass's own flag, no Windows switch).
    Presenter,
    /// Appearance by [`glass_sys::quick::APPEARANCE`] index; keyboard light 0 off ..= 3 high.
    Appearance(usize),
    Keyboard(u8),
    KeepAwake(usize),
    /// Ask first (opens [`Page::Confirm`]), or run now.
    Confirm(glass_sys::controls::Power),
    Power(glass_sys::controls::Power),
    Launch(Launch),
    /// A tray icon by index in `State::tray`; true: right click.
    TrayIcon(usize, bool),
    AppMenu(usize),
    /// Make this output / microphone (by index) the default one.
    Output(usize),
    Input(usize),
    /// Put the calendar page's typed event in Google Calendar.
    AddEvent,
    Week,
    Today,
    Date(Date),
    Advance(bool),
    Scroll(bool),
    /// The bar's and the Dock's glass while `State::app_glass`'s app is in front (the bar
    /// saves it).
    AppGlass(glass_sys::tint::AppLook),
    None,
}
impl Action {
    pub fn motion(self) -> &'static str {
        match self {
            Self::Wifi | Self::Bluetooth => "switches",
            Self::Studio(_) => "checkbox",
            Self::Presenter => "cc_toggles",
            Self::Toggle(_)
            | Self::Appearance(_)
            | Self::Keyboard(_)
            | Self::KeepAwake(_)
            | Self::Hdr => "cc_toggles",
            Self::FocusMode(_) => "checkbox",
            Self::Scan => "wifi_search",
            Self::Level(Level::Display | Level::Warmth) => "brightness",
            Self::Level(_) | Self::Mute | Self::Mic => "volume",
            Self::Plans
            | Self::Plan(_)
            | Self::Rate(_)
            | Self::Scale(_)
            | Self::StudioLevel(..) => "power_plan",
            Self::Open(Page::Power) => "power_mode",
            Self::Edit | Self::Pick(_) | Self::Change(..) => "settings_page",
            Self::Network(_) | Self::Device(_) => "bt_connected",
            _ => "menus",
        }
    }
}
#[derive(Clone, Copy, Default)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}
pub const fn rect(x: u32, y: u32, w: u32, h: u32) -> Rect {
    Rect { x, y, w, h }
}
impl Rect {
    pub fn right(self) -> u32 {
        self.x + self.w
    }
    pub fn bottom(self) -> u32 {
        self.y + self.h
    }
    pub fn inset(self, x: u32, y: u32) -> Self {
        rect(
            self.x + x,
            self.y + y,
            self.w.saturating_sub(2 * x),
            self.h.saturating_sub(2 * y),
        )
    }
}
#[derive(Clone, Copy)]
pub struct Theme {
    pub material: Material,
    pub background: u32,
    pub tile: u32,
    /// A selected tile.
    pub(crate) on: u32,
    pub ink: u32,
    pub muted: u32,
    pub hover: u32,
    pub track: u32,
    pub fill: u32,
    pub line: u32,
}
impl Theme {
    /// A feature's own colour, or the ink with "Colourful icons" off.
    pub fn hue(&self, color: u32) -> u32 {
        glass_sys::tint::hue(color, self.ink)
    }
    pub fn new(light: bool, material: Material) -> Self {
        if light {
            Self {
                material,
                background: 0xf2f3f4f9,
                tile: 0xbaffffff,
                on: 0xbaffffff,
                ink: 0xff1c1d23,
                muted: 0xff232630,
                hover: 0x18001f54,
                track: 0xffd6dce9,
                fill: 0xff086ad7,
                line: 0x250e1a32,
            }
        } else {
            Self {
                material,
                background: 0xf40b0e15,
                tile: 0x45616a79,
                on: 0x45616a79,
                ink: 0xfffafbff,
                muted: 0xffeff3ff,
                hover: 0x0fffffff,
                track: 0xff515664,
                fill: 0xffedf2ff,
                line: 0x24ffffff,
            }
        }
    }
}
pub fn battery(ui: &Ui, key: usize, segments: u8, ac: bool, color: u32) -> Result<Node> {
    let x = if ac { 11 } else { 0 };
    let mut children = vec![
        (
            x,
            2,
            Node::leaf(
                23,
                12,
                Paint::Rect {
                    argb: 0,
                    radius: 3.,
                    border: Some(color),
                },
            )?
            .keyed(key + 10),
        ),
        (
            x + 24,
            6,
            shape(rect(0, 0, 2, 4), color, 1.)?.keyed(key + 11),
        ),
    ];
    if ac {
        let bolt = ui.symbol('\u{e945}', 11., color)?.keyed(key + 12);
        let (w, h) = bolt.size();
        children.push((
            11u32.saturating_sub(w) / 2,
            16u32.saturating_sub(h) / 2,
            bolt,
        ));
    }
    for i in 0..5u8 {
        let fill = if i < segments {
            color
        } else {
            color & 0xffffff | 0x44000000
        };
        children.push((
            x + 2 + 4 * u32::from(i),
            4,
            shape(rect(0, 0, 3, 8), fill, 1.)?.keyed(key + i as usize),
        ));
    }
    Ok(Node::leaf(x + 26, 16, Paint::Empty)?
        .keyed(key + 15)
        .with_children(children)?)
}
pub fn shape(r: Rect, color: u32, radius: f32) -> Result<Node> {
    Ok(Node::leaf(
        r.w,
        r.h,
        Paint::Rect {
            argb: color,
            radius,
            border: None,
        },
    )?)
}
#[derive(Clone, Copy)]
pub struct Hit {
    pub id: usize,
    pub r: Rect,
    pub action: Action,
}
impl Hit {
    pub fn level(self, x: f32) -> u8 {
        (((x - self.r.x as f32) / self.r.w as f32).clamp(0., 1.) * 100.).round() as u8
    }
}
pub struct Frame {
    pub tree: Node,
    pub hits: Vec<Hit>,
    pub pulse: Vec<usize>,
    /// Marks that turn while their row waits for Windows.
    pub spin: Vec<usize>,
    /// The glass drops: (the drop, the chosen word on it).
    pub(crate) picks: Vec<(usize, usize)>,
    pub max_scroll: u32,
    pub reveal: u32,
    /// Where the scrolled rows start: everything above stays put.
    pub top: u32,
    /// The tiles' places on the panel, not scrolled.
    pub slots: Vec<crate::grid::Slot>,
    /// Read by the margin test only.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) boxes: Vec<(Rect, bool)>,
}
impl Frame {
    pub fn find(&self, key: usize) -> Option<Hit> {
        self.hits.iter().copied().find(|h| h.id == key)
    }
    pub fn install(&self, host: &glass_ui::Host) -> Result<Vec<usize>> {
        let mut regions: Vec<_> = self
            .hits
            .iter()
            .filter(|h| self.max_scroll == 0 || h.r.y < self.top)
            .map(|Hit { id, r, .. }| (*id, [r.x, r.y, r.w, r.h]))
            .collect();
        let (w, h) = self.tree.size();
        regions.push((SHELL, [10, 10, w - 20, h - 20]));
        host.regions(&regions)?;
        Ok(self
            .hits
            .iter()
            .map(|h| h.id)
            .chain(std::iter::once(SHELL))
            .collect())
    }
}
/// A centred label or glyph spans its whole box: "9%" -> "10%", "Refresh" -> "Searching…"
/// or sun -> moon keep one size and place, so the change repaints the sprite instead of
/// a FLIP sliding the text (or a pressed/spinning glyph pivoting off its centre).
fn fill(node: Node, width: u32) -> Result<Node> {
    if node.size().0 < width {
        Ok(node.fixed_width(width, glass_ui::Align::Center)?)
    } else {
        Ok(node)
    }
}
pub struct Canvas<'a> {
    pub ui: &'a Ui,
    pub theme: Theme,
    pub hover: Option<usize>,
    pub pressed: Option<usize>,
    pub(crate) nodes: Vec<(u32, u32, Node)>,
    pub(crate) editing: bool,
    /// How this page's parts leave.
    pub(crate) out: glass_ui::Appear,
    pub hits: Vec<Hit>,
    pub pulse: Vec<usize>,
    pub spin: Vec<usize>,
    pub(crate) picks: Vec<(usize, usize)>,
    pub(crate) slots: Vec<crate::grid::Slot>,
    /// Every text box and plate drawn (true: plate), in panel coordinates: the margin test.
    pub(crate) boxes: Vec<(Rect, bool)>,
}
impl<'a> Canvas<'a> {
    pub fn new(ui: &'a Ui, theme: Theme, hover: Option<usize>, pressed: Option<usize>) -> Self {
        Self {
            ui,
            theme,
            hover,
            pressed,
            nodes: Vec::new(),
            editing: false,
            out: glass_ui::Appear::EXIT,
            hits: Vec::new(),
            pulse: Vec::new(),
            spin: Vec::new(),
            picks: Vec::new(),
            slots: Vec::new(),
            boxes: Vec::new(),
        }
    }
    pub fn node(&mut self, key: usize, x: u32, y: u32, node: Node) {
        self.nodes.push((x, y, node.keyed(key)))
    }
    pub fn shape(&mut self, key: usize, r: Rect, color: u32, radius: f32) -> Result<()> {
        let tile = color == self.theme.tile || color == self.theme.on;
        if tile {
            self.boxes.push((r, true));
        }
        let node = if tile {
            Node::leaf(
                r.w,
                r.h,
                Paint::Rect {
                    argb: color,
                    radius,
                    border: Some(0x45ffffff),
                },
            )?
        } else {
            shape(r, color, radius)?
        };
        self.node(key, r.x, r.y, node);
        Ok(())
    }
    pub fn text(
        &mut self,
        key: usize,
        r: Rect,
        text: &str,
        em: bool,
        ink: u32,
        center: bool,
    ) -> Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        self.boxes.push((r, false));
        let node = self.ui.label(
            text,
            if em { 13. } else { 12. },
            if em { 600 } else { 400 },
            r.w,
            true,
            ink,
        )?;
        let node = if center { fill(node, r.w)? } else { node };
        let (w, h) = node.size();
        self.node(
            key,
            r.x + if center { r.w.saturating_sub(w) / 2 } else { 0 },
            r.y + r.h.saturating_sub(h) / 2,
            node,
        );
        Ok(())
    }
    pub fn icon(&mut self, key: usize, r: Rect, icon: char, size: f32, ink: u32) -> Result<()> {
        let node = fill(self.ui.symbol(icon, size, ink)?, r.w)?;
        let (w, h) = node.size();
        self.node(
            key,
            r.x + r.w.saturating_sub(w) / 2,
            r.y + r.h.saturating_sub(h) / 2,
            node,
        );
        Ok(())
    }
    /// The mark that turns while something is waited for, in the middle of `r` (`key + 1` turns
    /// inside its layer, so the layer can fade in and out).
    pub(crate) fn waiting(&mut self, key: usize, r: Rect) -> Result<()> {
        let ring = self.ui.symbol('\u{e895}', 14., self.theme.ink)?;
        let (w, h) = ring.size();
        let ring =
            Node::leaf(w, h, Paint::Empty)?.with_children(vec![(0, 0, ring.keyed(key + 1))])?;
        let (x, y) = (r.w.saturating_sub(w) / 2, r.h.saturating_sub(h) / 2);
        self.node(key, r.x + x, r.y + y, ring);
        self.spin.push(key + 1);
        Ok(())
    }
    pub fn target(
        &mut self,
        id: usize,
        r: Rect,
        action: Action,
        name: &str,
        role: Role,
    ) -> Result<()> {
        self.hit(id, r, action, name, role, (r.h as f32 / 2.).min(13.))
    }
    /// A target whose hover/press fill has `radius` (a round button's is a circle).
    pub(crate) fn hit(
        &mut self,
        id: usize,
        r: Rect,
        action: Action,
        name: &str,
        role: Role,
        radius: f32,
    ) -> Result<()> {
        if self.editing || matches!(action, Action::None) {
            return Ok(());
        }
        let fill = if self.pressed == Some(id) {
            self.theme.line
        } else if self.hover == Some(id) {
            self.theme.hover
        } else {
            0
        };
        self.node(id, r.x, r.y, shape(r, fill, radius)?.accessible(name, role));
        self.hits.push(Hit { id, r, action });
        Ok(())
    }
    pub fn button(
        &mut self,
        key: usize,
        r: Rect,
        title: &str,
        active: bool,
        action: Action,
    ) -> Result<()> {
        self.chip(key, r, title, active.then_some(BLUE), action)
    }
    /// A pill filled with `on` (its feature's colour) while picked, else grey.
    pub fn chip(
        &mut self,
        key: usize,
        r: Rect,
        title: &str,
        on: Option<u32>,
        action: Action,
    ) -> Result<()> {
        self.shape(key + 1, r, on.unwrap_or(self.theme.hover), r.h as f32 * 0.5)?;
        let ink = on.map_or(self.theme.ink, on_ink);
        self.text(key + 2, r.inset(5, 0), title, false, ink, true)?;
        self.target(key, r, action, title, Role::Button)
    }
    pub fn glyph_button(
        &mut self,
        key: usize,
        r: Rect,
        icon: char,
        title: &str,
        active: bool,
        action: Action,
    ) -> Result<()> {
        self.disc_button(key, r, icon, title, active.then_some(BLUE), action)
    }
    /// A round button filled with `on` (its feature's colour) or, off, a grey disc, so the
    /// press (0.85 on the disc) is a circle too.
    pub fn disc(&mut self, key: usize, r: Rect, color: u32) -> Result<()> {
        let radius = r.h as f32 * 0.5;
        if r.w != r.h || r.h < 28 {
            return self.shape(key, r, color, radius);
        }
        let face = shape(r, color, radius)?.with_children(vec![(
            0,
            0,
            glass_ui::face_light(r.h, true)?,
        )])?;
        self.node(key, r.x, r.y, face);
        Ok(())
    }
    pub fn disc_button(
        &mut self,
        key: usize,
        r: Rect,
        icon: char,
        title: &str,
        on: Option<u32>,
        action: Action,
    ) -> Result<()> {
        self.disc(key + 1, r, on.unwrap_or(self.theme.hover))?;
        let ink = on.map_or(self.theme.ink, on_ink);
        self.icon(key + 2, r, icon, 15., ink)?;
        self.hit(key, r, action, title, Role::Button, r.h as f32 * 0.5)
    }
    pub fn switch(
        &mut self,
        key: usize,
        r: Rect,
        state: Option<bool>,
        title: &str,
        action: Action,
    ) -> Result<()> {
        let enabled = state == Some(true);
        let track = r.inset(0, (r.h - 22) / 2);
        self.shape(
            key + 1,
            track,
            if enabled {
                GREEN
            } else if self.theme.ink == 0xff1c1d23 {
                0xff7f8692
            } else {
                self.theme.track
            },
            11.,
        )?;
        let held = self.pressed == Some(key);
        let w = if held { 22 } else { 18 };
        let x = if enabled { r.right() - 2 - w } else { r.x + 2 };
        self.shape(
            key + 2,
            rect(x, track.y + 2, w, 18),
            if state.is_some() {
                0xffffffff
            } else {
                0x88ffffff
            },
            9.,
        )?;
        if state.is_some() {
            self.target(key, r, action, title, Role::CheckBox)?
        }
        Ok(())
    }
    pub fn slider(
        &mut self,
        key: usize,
        r: Rect,
        level: Level,
        title: &str,
        value: Option<u8>,
    ) -> Result<()> {
        let track = r.inset(0, (r.h - 18) / 2);
        self.shape(key + 2, track, self.theme.track, 9.)?;
        if let Some(value) = value {
            self.target(key, r, Action::Level(level), title, Role::Slider)?;
            self.node(
                key + 1,
                track.x,
                track.y,
                shape(track, self.theme.fill, 9.)?.filled(value.min(100) as f32 / 100.)?,
            );
        } else {
            self.text(key + 3, track, "Unavailable", false, self.theme.ink, true)?
        }
        Ok(())
    }
    pub fn finish(mut self, width: u32, height: u32, max_scroll: u32) -> Result<Frame> {
        let w = width + 2 * OUTER;
        let h = height + 2 * OUTER;
        let mut nodes = Vec::new();
        // One plate across page heights, so it springs to its new size with its glass. Only
        // another width swaps it at once.
        let key = |i: usize| SHADOW + i + if width == WIDTH { 0 } else { 1 << 20 };
        let r = rect(10, 10, w - 20, h - 20);
        nodes.push((
            r.x - glass_ui::SHADOW_REACH,
            r.y - glass_ui::SHADOW_REACH + glass_ui::SHADOW_DROP,
            Node::shadow(r.w, r.h, 22.)?
                .keyed(key(0))
                .entering(glass_ui::Appear::NONE)
                .leaving(glass_ui::Appear::NONE),
        ));
        nodes.push((
            10,
            10,
            Node::leaf(
                r.w,
                r.h,
                Paint::Rect {
                    argb: self.theme.background,
                    radius: 22.,
                    // Keep the outer highlight independent of the text tint.
                    border: Some(if self.theme.ink == 0xff1c1d23 {
                        0x9affffff
                    } else {
                        0x4affffff
                    }),
                },
            )?
            .material(self.theme.material)
            .keyed(key(4))
            .entering(glass_ui::Appear::NONE)
            .leaving(glass_ui::Appear::NONE),
        ));
        nodes.append(&mut self.nodes);
        let tree = Node::leaf(w, h, Paint::Empty)?
            .keyed(SHELL)
            .transparent()
            .with_children(nodes)?;
        Ok(Frame {
            tree,
            hits: self.hits,
            pulse: self.pulse,
            spin: self.spin,
            picks: self.picks,
            max_scroll,
            reveal: 0,
            top: crate::render::TOP,
            slots: self.slots,
            boxes: self.boxes,
        })
    }
}
#[test]
fn pill_and_switch_contrast() {
    let white_ratio = |argb: u32| {
        let channel = |shift: u32| {
            let v = ((argb >> shift) & 255) as f64 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        1.05 / (0.05 + 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0))
    };
    assert!(white_ratio(BLUE) >= 4.5 && white_ratio(GREEN) >= 4.5 && white_ratio(PURPLE) >= 4.5);
    for c in [SLATE, MAGENTA, OLIVE, NAVY] {
        assert!(white_ratio(c) >= 4.5, "{c:x}");
    }
    assert!(white_ratio(0xff7f8692) >= 3.);
}
#[test]
fn level_and_contrast() {
    let hit = Hit {
        id: 1,
        r: rect(30, 20, 200, 24),
        action: Action::Level(Level::Sound),
    };
    for (x, value) in [
        (0., 0),
        (30., 0),
        (80., 25),
        (130., 50),
        (230., 100),
        (340., 100),
    ] {
        assert_eq!(hit.level(x), value)
    }
    for light in [false, true] {
        let t = Theme::new(light, Material::default());
        let brightness = |v: u32| ((v >> 16 & 255) * 3 + (v >> 8 & 255) * 6 + (v & 255)) / 10;
        assert!(brightness(t.track).abs_diff(brightness(t.fill)) > 90);
    }
}
#[test]
fn one_soft_shadow_under_the_plate() -> Result<()> {
    let ui = Ui::new_proof()?;
    let t = Theme::new(false, Material::default());
    let f = Canvas::new(&ui, t, None, None).finish(WIDTH, 200, 0)?;
    let below = f.tree.children();
    let shadows = below
        .iter()
        .filter(|n| matches!(n.paint(), Paint::Shadow { .. }))
        .count();
    let (plate, w, h) = (f.tree.children().last().ok_or("plate")?, WIDTH + 16, 216);
    assert_eq!((shadows, below.len()), (1, 2), "no stacked rings");
    assert_eq!((plate.size(), plate.origin()), ((w, h), (10, 10)));
    // Inside the window: 8 round the plate, 2 lower.
    assert_eq!(below[0].size(), (w + 16, h + 16));
    assert_eq!(below[0].origin(), (2, 4));
    assert!(4 + h + 16 <= f.tree.size().1);
    Ok(())
}
#[test]
fn the_glass_tile_is_named_in_full_at_both_sizes() -> Result<()> {
    let ui = Ui::new_proof()?;
    let title = Tile::Glass.title();
    assert_eq!((title, Tile::Glass.key()), ("Liquid Glass", "glass"));
    for wide in ["w", "s"] {
        let mut s = crate::fixtures::sample();
        s.grid = crate::grid::Grid::parse(&format!("glass:{wide}"));
        let f = crate::render::render(&ui, &s, Theme::new(false, Material::default()), 760)?;
        let key = crate::render::tile_id(Tile::Glass) + 3;
        let [_, _, w, _] = f.tree.rect_of(key).ok_or("title")?;
        let full = ui.label(title, 13., 600, 8192, true, 0xffffffff)?.size().0;
        assert!(w >= full, "{wide}: {w} < {full}");
    }
    Ok(())
}
