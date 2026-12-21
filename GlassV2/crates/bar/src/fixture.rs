//! Hidden deterministic workload. No live readers, input or configuration changes.
use crate::{
    animations::{Effects, resolve},
    draw::{Panel, Player, panel, render},
    *,
};
use glass_ui::{Host, Kind, Preset, Ui};
pub struct Fixture {
    effects: Effects,
    previous: Option<Placement>,
    interaction: Interaction,
    player: Player,
}
impl Fixture {
    pub fn start(ui: &Ui) -> Result<(Self, Host<'_>)> {
        let mut d = Data::fixture(false);
        d.charging = false;
        let h = Interaction::default();
        let (p, node) = render(ui, 1440, &Settings::default(), &d, Time::SAMPLE, &h, 0)?;
        let mut host = ui.host(Kind::Bar, &node, 200, false)?;
        host.place([0, 76], 0., 0)?;
        Ok((
            Self {
                effects: Effects::default(),
                previous: Some(p),
                interaction: h,
                player: Player::default(),
            },
            host,
        ))
    }
    pub fn step(&mut self, ui: &Ui, host: &mut Host, index: u64) -> Result<()> {
        let s = Settings {
            looks: ((index / 4) % 32) as u8,
            separate: index % 8 >= 4,
            compact: index % 80 >= 60,
            charge: if index % 16 >= 8 {
                Charge::Pulse
            } else {
                Charge::Shimmer
            },
            ..Settings::default()
        };
        let mut d = Data::fixture(index % 12 < 9);
        d.battery = Some((index % 101) as u8);
        d.charging = index % 18 < 12;
        d.mic = index % 32 < 5;
        d.camera = index % 30 < 4;
        d.wifi = Some(index % 12 < 8);
        d.muted = index % 10 < 4;
        let now = index * 100;
        let route = match index % 12 {
            0..=5 => Some(Route::Song),
            6..=7 => Some(Route::Sound),
            8..=10 => Some(Route::Battery),
            _ => None,
        };
        self.interaction.enter(route, now);
        self.interaction.pressed = if index.is_multiple_of(2) { route } else { None };
        let t = Time {
            minute: (index % 60) as u16,
            ..Time::SAMPLE
        };
        let (p, node) = render(ui, 1440, &s, &d, t, &self.interaction, now)?;
        host.animate_tree(node, resolve(&s, &d, Preset::Default, "layout"))?;
        self.effects
            .apply(host, self.previous.as_ref(), &p, &s, &d, &self.interaction)?;
        self.previous = Some(p);
        if index % 12 == 5 {
            self.player.action(860 + ((index / 12) % 5) as usize);
            self.player
                .seek_fraction((index % 420) as f32 / 419., d.duration);
            let node = panel(ui, Panel::Player, &s, &d, &self.player)?;
            let card = ui.host(Kind::Bar, &node, 200, false)?;
            card.seed(800, 0.96, 0.)?;
            let mut body = card.anchored(800, [0.5, 0.])?;
            let pop = resolve(&s, &d, Preset::Snappy, "popup");
            body.press(1., pop)?;
            body.opacity(1., pop)?;
        }
        Ok(())
    }
}
#[test]
fn hidden_mix() -> Result<()> {
    let ui = Ui::new()?;
    let (mut workload, mut host) = Fixture::start(&ui)?;
    for index in [1, 2, 3, 4, 5, 6, 7, 9, 11, 12, 41, 63, 64, 112, 127, 128] {
        workload.step(&ui, &mut host, index)?;
        assert!(!host.visible());
    }
    Ok(())
}
