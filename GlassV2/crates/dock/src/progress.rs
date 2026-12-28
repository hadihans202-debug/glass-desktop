//! The download bar under an app's icon: it fills where the size is known (Steam) and a
//! segment slides along it where it is not (browsers say the size only at the end). The icon
//! hops once when a download ends. The bar part's live worker is the only reader of downloads
//! (`glass_sys::live::download_marks`): which program and how far, never a name.
use super::*;
use glass_sys::{
    live::{DownloadMark, DownloadMarks},
    tint,
};
use glass_ui::{Curve, Loop};

/// Windows and pins that belong to a download's source (`DownloadMark::source`).
pub(super) fn programs(source: &str) -> &'static [&'static str] {
    match source {
        "Steam" => &["steam", "steamwebhelper"],
        "Epic" => &["epicgameslauncher"],
        _ => glass_sys::live::browsers(source),
    }
}
fn owns(item: &Item, source: &str) -> bool {
    let is = |path: &str| {
        Path::new(path).file_stem().is_some_and(|stem| {
            programs(source)
                .iter()
                .any(|p| stem.eq_ignore_ascii_case(p))
        })
    };
    // An installed web app runs in the browser's exe but downloads nothing itself.
    let web_app = |id: &str| id.to_ascii_lowercase().contains("_crx_");
    item.windows
        .iter()
        .any(|w| is(&w.path) && !w.aumid.as_deref().is_some_and(web_app))
        // Steam and Epic download from the tray too, with no window.
        || matches!(source, "Steam" | "Epic") && matches!(&item.key, Key::App(Identity::Exe(p)) if is(p))
}
/// None: no bar; Some(None): the segment slides; Some(Some(f)): filled to the mean of its
/// downloads, when all their sizes are known.
fn bar_for(item: &Item, running: &[DownloadMark]) -> Option<Option<f32>> {
    let own = || running.iter().filter(|m| owns(item, m.source));
    let count = own().count();
    (count > 0).then(|| {
        let sum: Option<f32> = own().map(|m| m.fraction).sum();
        sum.map(|s| (s / count as f32).clamp(0., 1.))
    })
}
/// "Downloads in colour" switches the ring and the bar off. (Plain icons keep a plain bar.)
fn shown() -> bool {
    tint::switches() & tint::NO_DOCK_DOWNLOAD == 0
}
/// The ring on the Downloads tile and the bars under the programs' icons, as of `running`.
pub(super) fn set(slots: &mut [Slot], running: &[DownloadMark]) {
    let bars = shown();
    for s in slots {
        s.bar = if bars {
            bar_for(&s.item, running)
        } else {
            None
        };
        s.downloading = !running.is_empty()
            && tint::dock_download()
            && s.item.key == Key::Fixed(glass_core::dock::Fixed::Downloads);
    }
}
/// The sources that finished something since `before`.
pub(super) fn ended(before: &DownloadMarks, now: &DownloadMarks) -> Vec<&'static str> {
    now.finished
        .iter()
        .filter(|f| !before.finished.contains(f))
        .map(|f| f.0)
        .collect()
}
fn alike(a: Motion, b: Motion) -> bool {
    (a.live, a.fade, a.instant) == (b.live, b.fade, b.instant)
}
impl Scene<'_> {
    /// Newer fractions for the same bars: each fill glides to its own.
    pub(super) fn fill(&mut self, slots: &[Slot], motion: Motion) -> Result<()> {
        for (old, new) in self.slots.iter_mut().zip(slots) {
            if old.bar != new.bar
                && let Some(Some(f)) = new.bar
            {
                let id = draw::FILL + old.id;
                self.host
                    .fill_track_to(id, f, 450., Curve::Standard, motion)?;
            }
            old.bar = new.bar;
        }
        Ok(())
    }
    /// The icons of the programs in `ended` hop once.
    pub(super) fn arrived(&mut self, ended: &[&str], motion: Motion) {
        if motion.instant || motion.fade || self.away || !shown() {
            return;
        }
        for i in 0..self.slots.len() {
            if ended.iter().any(|s| owns(&self.slots[i].item, s)) {
                self.fx.attention(self.slots[i].id);
            }
        }
    }
    /// Segments slide only while `on` (motion allowed, on screen); else they rest in the
    /// middle of their track. Called every pass, does something only on a change.
    pub(super) fn slide_bars(&mut self, on: bool) -> Result<()> {
        let want = |s: &&Slot| on && s.bar == Some(None);
        let ids = self.slots.iter().filter(want).map(|s| s.id);
        if ids.clone().eq(self.sliding.iter().copied()) {
            return Ok(());
        }
        let next: Vec<usize> = ids.collect();
        for (from, to, on) in [(&self.sliding, &next, false), (&next, &self.sliding, true)] {
            for id in from.iter().filter(|id| !to.contains(id)) {
                let layer = draw::SLIDE + id;
                // (one that left with its download has nothing to stop)
                if on || self.host.layer(layer).is_ok() {
                    self.host.repeat(layer, Loop::Slide, 0., 30, on)?;
                }
            }
        }
        self.sliding = next;
        Ok(())
    }
    /// Motion was switched or the power changed while the ring turns.
    pub(super) fn turn_ring(&self, before: Motion, now: Motion) {
        if !alike(before, now) {
            for s in self.slots.iter().filter(|s| s.downloading) {
                let _ = self.host.download(s.id + 7, now);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glass_sys::desktop::dock::AppWindow;
    fn window(path: &str, aumid: Option<&str>) -> AppWindow {
        AppWindow {
            id: 1,
            pid: 1,
            path: path.into(),
            aumid: aumid.map(Into::into),
            minimized: false,
            foreground: false,
            tucked: false,
        }
    }
    fn app(path: &str, windows: Vec<AppWindow>) -> Item {
        Item {
            key: Key::App(Identity::Exe(path.into())),
            pinned: true,
            windows,
        }
    }
    fn mark(source: &'static str, fraction: Option<f32>) -> DownloadMark {
        DownloadMark { source, fraction }
    }
    const CHROME: &str = r"c:\b\Chrome.exe";
    #[test]
    fn each_download_lands_under_its_own_program() {
        let open = app(CHROME, vec![window(CHROME, None)]);
        let fox = app(r"c:\f\firefox.exe", vec![window(r"c:\f\firefox.exe", None)]);
        let steam = app(r"c:\s\steam.exe", vec![]);
        let browser = [mark("Browser", None)];
        assert_eq!(bar_for(&open, &browser), Some(None));
        assert_eq!(bar_for(&fox, &browser), None);
        assert_eq!(bar_for(&fox, &[mark("Firefox", None)]), Some(None));
        assert_eq!(bar_for(&app(CHROME, vec![]), &browser), None, "not running");
        let web = window(CHROME, Some("Chrome._crx_abc"));
        assert_eq!(bar_for(&app(CHROME, vec![web]), &browser), None, "web app");
        // Steam from the tray, its size known; two games: the mean; one unknown: no fill.
        let games = [mark("Steam", Some(0.2)), mark("Steam", Some(0.6))];
        let mean = bar_for(&steam, &games).flatten().expect("a fill");
        assert!((mean - 0.4).abs() < 1e-5);
        let mixed = [mark("Steam", Some(0.2)), mark("Steam", None)];
        assert_eq!(bar_for(&steam, &mixed), Some(None));
        assert_eq!(bar_for(&steam, &browser), None);
        let epic = app(r"c:\e\EpicGamesLauncher.exe", vec![]);
        assert_eq!(bar_for(&epic, &[mark("Epic", None)]), Some(None));
        assert_eq!(bar_for(&open, &[]), None);
    }
    #[test]
    fn only_the_browser_that_downloads_gets_the_bar_and_the_hop() -> Result<()> {
        let edge = r"c:\e\msedge.exe";
        let items = [CHROME, edge].map(|p| app(p, vec![window(p, None)]));
        let known = [mark("msedge", None)];
        assert_eq!(
            items.each_ref().map(|i| bar_for(i, &known)),
            [None, Some(None)]
        );
        let ui = Ui::new_proof()?;
        let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
        let style = (48, glass_ui::Material::default(), 0x182233);
        for (source, hops) in [("msedge", vec![edge]), ("Browser", vec![CHROME, edge])] {
            let slots = Cache::default().slots(items.to_vec(), &HashMap::new());
            let mut s = Scene::present(&ui, None, slots, style, Edge::Bottom, motion, true)?;
            s.arrived(&[source], motion);
            let name = |s: &Slot| match &s.item.key {
                Key::App(Identity::Exe(p)) => p.clone(),
                _ => String::new(),
            };
            let up: Vec<_> = (s.slots.iter().filter(|x| s.fx.hopping(x.id)))
                .map(name)
                .collect();
            assert_eq!(up, hops);
        }
        Ok(())
    }
    #[test]
    fn a_finish_is_news_once() {
        let mut was = DownloadMarks::default();
        let mut now = was.clone();
        now.finished.push(("Browser", 1));
        assert_eq!(ended(&was, &now), ["Browser"]);
        assert!(ended(&now, &now).is_empty());
        was = now.clone();
        now.finished[0].1 = 2;
        assert_eq!(ended(&was, &now), ["Browser"], "the same file again");
    }
    #[test]
    fn the_switch_and_plain_icons_reach_the_bar() {
        let items = vec![
            app(CHROME, vec![window(CHROME, None)]),
            Item {
                key: Key::Fixed(glass_core::dock::Fixed::Downloads),
                pinned: true,
                windows: vec![],
            },
        ];
        let mut slots = Cache::default().slots(items, &HashMap::new());
        let running = [mark("Browser", None)];
        let mut look = |bits| {
            tint::force_switches(Some(bits));
            set(&mut slots, &running);
            tint::force_switches(None);
            (slots[0].bar, slots[1].bar, slots[1].downloading)
        };
        assert_eq!(look(0), (Some(None), None, true));
        assert_eq!(look(tint::NO_DOCK_DOWNLOAD), (None, None, false));
        // Plain icons: a plain bar, and the ring gone as before.
        assert_eq!(look(tint::MONO), (Some(None), None, false));
    }
    /// The whole life of a bar in a hidden Dock: it slides, stops with the motion, fills once
    /// the size is known (another layer, so the loop is gone), keeps its fill, hops, leaves.
    #[test]
    fn a_bar_slides_then_fills_then_hops() -> Result<()> {
        let ui = Ui::new_proof()?;
        let path = r"c:\s\steam.exe";
        let mut slots =
            Cache::default().slots(vec![app(path, vec![window(path, None)])], &HashMap::new());
        let motion = Motion::resolve(Preset::Default, "layout", |_| None, true, false, false);
        let style = (48, glass_ui::Material::default(), 0x182233);
        let show = |old, slots: &[Slot]| {
            let slots = slots.to_vec();
            Scene::present(&ui, old, slots, style, Edge::Bottom, motion, true)
        };
        set(&mut slots, &[mark("Steam", None)]);
        let mut s = show(None, &slots)?;
        let id = s.slots[0].id;
        assert!(s.sliding.is_empty(), "still until the loop is asked for");
        s.slide_bars(true)?;
        assert_eq!(s.sliding, [id]);
        // Animations off (or the Dock slid away) in the middle of it, then on again.
        s.slide_bars(false)?;
        assert!(s.sliding.is_empty());
        s.slide_bars(true)?;
        // A redraw keeps the running loop.
        s = show(Some(s), &slots)?;
        assert_eq!(s.sliding, [id]);

        let before = s.slots.clone();
        set(&mut slots, &[mark("Steam", Some(0.25))]);
        assert!(!same_slots(&before, &slots), "another picture");
        s = show(Some(s), &slots)?;
        s.slide_bars(true)?;
        assert!(s.sliding.is_empty() && s.host.layer(draw::FILL + id).is_ok());

        let before = s.slots.clone();
        set(&mut slots, &[mark("Steam", Some(0.75))]);
        assert!(same_slots(&before, &slots), "more progress redraws no Dock");
        s.fill(&slots, motion)?;
        assert_eq!(s.slots[0].bar, Some(Some(0.75)));
        s = show(Some(s), &slots)?;

        s.arrived(&["Browser"], motion);
        assert!(!s.fx.launching());
        s.arrived(
            &["Steam"],
            Motion {
                instant: true,
                ..motion
            },
        );
        assert!(!s.fx.launching(), "Download bar off: no hop");
        s.arrived(&["Steam"], motion);
        assert!(s.fx.launching());

        set(&mut slots, &[]);
        s = show(Some(s), &slots)?;
        s.slide_bars(true)?;
        assert!(s.sliding.is_empty() && s.slots[0].bar.is_none());
        Ok(())
    }
    /// A quarter filled reads as a quarter; a still segment rests in the middle, so it never
    /// reads as "40% done".
    #[test]
    fn a_still_bar_says_what_it_knows() -> Result<()> {
        let ui = Ui::new_proof()?;
        let path = r"c:\s\steam.exe";
        let slots = Cache::default().slots(vec![app(path, vec![])], &HashMap::new());
        for (bar, want) in [
            (Some(None), [false, true, false]),
            (Some(Some(0.25)), [true, false, false]),
            (Some(Some(1.)), [true, true, true]),
            (None, [false; 3]),
        ] {
            let mut slots = slots.clone();
            slots[0].bar = bar;
            let style = glass_ui::Material::default();
            let f = draw::frame(&ui, &slots, 48, Edge::Bottom, 900, style, 0x182233)?;
            let host = ui.host(Kind::Bar, &f.tree, 100, false)?;
            let mut shot = glass_ui::diagnostics::Observer::proof(&host)?;
            let [ax, ay, aw, _] = f.areas[0].1;
            // The middle of the track's height; near its left end, its middle, its right end.
            let (mid, y) = (ax + aw / 2, ay + 9 + 48 - 5);
            let mut seen = None;
            let start = std::time::Instant::now();
            while start.elapsed() < Duration::from_millis(300) {
                Input::pump(&mut [])?;
                Input::wait(&host, Duration::from_millis(8))?;
                shot.inspect_fixture(None, |w, _, px| {
                    seen = Some([mid - 11, mid, mid + 11].map(|x| {
                        let i = ((y * w + x) * 4) as usize;
                        px[i] > 180 && px[i + 2] < 90
                    }));
                })?;
            }
            assert_eq!(seen, Some(want), "{bar:?}");
        }
        Ok(())
    }
}
