//! On-screen frame proofs of Glass's own windows (WGC of that window only, never the
//! desktop): `--motion-frames <dir>` runs Spotlight typing, Apps open + page swipes and
//! Mission Control open/hover/close; `--warm-proof` times the shell's pre-warmed first opens.
//! Each run stops at once if the mouse or keyboard is used or something goes full screen.
use crate::Result;
use glass_ui::{
    Host, Input,
    diagnostics::{self as dx, Observer},
};
use std::time::{Duration, Instant};

// Video proof is a separate pass. PNG readback would contaminate timing.
#[cfg(test)]
thread_local! { static RECORD: std::cell::RefCell<Option<std::path::PathBuf>> = const {std::cell::RefCell::new(None)}; }
#[test]
#[ignore = "on-screen synthetic windows only, exclusive input guard"]
fn record_fixture_video() -> Result<()> {
    let root =
        std::path::PathBuf::from(std::env::var_os("GLASS_VIDEO_DIR").ok_or("missing output")?);
    for (name, run) in [
        (
            "search",
            crate::search::frames as fn(&std::path::Path) -> Result<Vec<String>>,
        ),
        ("apps", crate::apps::frames),
        ("mission", crate::mission::frames),
    ] {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir)?;
        RECORD.set(Some(dir.clone()));
        let result = run(&dir);
        RECORD.set(None);
        result?;
    }
    Ok(())
}
pub(crate) struct Rec {
    obs: Observer,
    frames: Vec<i64>,
    handlers: Vec<f64>,
    counts: (u64, u64),
    input: u32,
    begin: Instant,
    full: glass_sys::desktop::Fullscreen,
}
impl Rec {
    pub fn new(host: &Host) -> Result<Self> {
        let mut full = glass_sys::desktop::Fullscreen::default();
        if full.active(&[]).map_err(|e| format!("fullscreen: {e}"))?
            || glass_sys::desktop::game_foreground()
        {
            return Err("stopped: a game or full-screen window".into());
        }
        Ok(Self {
            obs: Observer::new(host).map_err(|e| format!("capture: {e}"))?,
            frames: vec![],
            handlers: vec![],
            counts: dx::presentation_counts().map_err(|e| format!("dwm counts: {e}"))?,
            input: dx::last_input().map_err(|e| format!("last input: {e}"))?,
            begin: Instant::now(),
            full,
        })
    }
    fn guard(&mut self) -> Result<()> {
        if dx::last_input()? != self.input {
            return Err("stopped: the mouse or keyboard was used".into());
        }
        if self.full.active(&[])? {
            return Err("stopped: something went full screen".into());
        }
        if self.begin.elapsed() > Duration::from_secs(40) {
            return Err("stopped: over 40 s".into());
        }
        Ok(())
    }
    /// One vblank: pump, wait for DWM, keep every captured frame's time.
    pub fn frame(&mut self) -> Result<()> {
        Input::pump(&mut [])?;
        glass_ui::flush_frame()?;
        #[cfg(test)]
        if let Some(dir) = RECORD.with_borrow(Clone::clone) {
            self.guard()?;
            let t = self.begin.elapsed().as_millis();
            self.obs
                .save_fixture(&dir.join(format!("frame-{t:08}.png")))?;
            return self.guard();
        }
        while let Some(t) = self.obs.time().map_err(|e| format!("sample: {e}"))? {
            self.frames.push(t)
        }
        self.guard()
    }
    pub fn run(&mut self, ms: u64) -> Result<()> {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            self.frame()?
        }
        Ok(())
    }
    /// Keep sampling until the compositor reports the batch done (2 s cap).
    pub fn until(&mut self, done: &glass_ui::Done) -> Result<Duration> {
        let start = Instant::now();
        while !done.finished() {
            self.frame()?
        }
        Ok(start.elapsed())
    }
    /// UI-thread time of one change (from `since` to now).
    pub fn handled(&mut self, since: Instant) {
        self.handlers.push(since.elapsed().as_secs_f64() * 1000.)
    }
    /// Save the window's next captured frame (taken between measured segments). A still
    /// window sends no frames, so layer `id` dips to 99 % opacity to make one.
    pub fn shot(&mut self, host: &Host, id: usize, path: &std::path::Path) -> Result<()> {
        while self.obs.time()?.is_some() {}
        let m =
            glass_ui::Motion::resolve(glass_ui::Preset::Snappy, "", |_| None, true, false, false);
        let poke = |to: f32| host.ease(id, "Opacity", to, 16., glass_ui::Curve::Linear, m);
        glass_ui::flush_frame()?;
        let mut saved = self.obs.save_fixture(path)?;
        let mut poked = false;
        for i in 0..8 {
            if saved {
                break;
            }
            poke(if i % 2 == 0 { 0.99 } else { 1. })?;
            poked = true;
            glass_ui::flush_frame()?;
            glass_ui::flush_frame()?;
            saved = self.obs.save_fixture(path)?;
        }
        if poked {
            poke(1.)?;
            glass_ui::flush_frame()?;
        }
        // The saved frame is not part of any segment's cadence.
        while self.obs.time()?.is_some() {}
        if saved {
            Ok(())
        } else {
            Err("no frame to save".into())
        }
    }
    /// The segment so far as one report line; starts the next segment.
    pub fn report(&mut self, name: &str) -> Result<String> {
        #[cfg(test)]
        if RECORD.with_borrow(Option::is_some) {
            return Ok("video only".into());
        }
        let (frames, handlers) = (
            std::mem::take(&mut self.frames),
            std::mem::take(&mut self.handlers),
        );
        let now = dx::presentation_counts()?;
        let (missed, dropped) = (now.0 - self.counts.0, now.1 - self.counts.1);
        self.counts = now;
        Ok(format!(
            "{name}: {}",
            stats(&frames, handlers, missed, dropped)
        ))
    }
}
/// avg/p99/worst of the gaps between captured frames (QPC 100 ns ticks); gaps over
/// 100 ms are rests with nothing changing, not late frames.
fn stats(frames: &[i64], mut handlers: Vec<f64>, missed: u64, dropped: u64) -> String {
    let mut gaps: Vec<f64> = frames
        .windows(2)
        .map(|w| (w[1] - w[0]) as f64 / 1e4)
        .filter(|g| *g < 100.)
        .collect();
    gaps.sort_by(f64::total_cmp);
    handlers.sort_by(f64::total_cmp);
    let pick = |v: &[f64], q: f64| {
        v.get(((v.len() as f64 * q) as usize).min(v.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0.)
    };
    let late = gaps.iter().filter(|g| **g > 12.5).count();
    let mut line = format!(
        "frames={} avg_ms={:.3} p99_ms={:.3} worst_ms={:.3} late={late} dwm_missed={missed} dwm_dropped={dropped}",
        frames.len(),
        gaps.iter().sum::<f64>() / gaps.len().max(1) as f64,
        pick(&gaps, 0.99),
        pick(&gaps, 1.),
    );
    if !handlers.is_empty() {
        line += &format!(
            " handler_avg_ms={:.2} handler_p99_ms={:.2} handler_max_ms={:.2}",
            handlers.iter().sum::<f64>() / handlers.len() as f64,
            pick(&handlers, 0.99),
            pick(&handlers, 1.)
        );
    }
    line
}
/// `--motion-frames <dir>`: the three on-screen runs; PNGs and `motion-frames.txt` go to `dir`.
pub fn run(dir: &str) -> Result<()> {
    let dir = std::path::Path::new(dir);
    std::fs::create_dir_all(dir)?;
    let mut lines = vec![];
    for (name, part) in [
        (
            "spotlight",
            crate::search::frames as fn(&std::path::Path) -> Result<Vec<String>>,
        ),
        ("apps", crate::apps::frames),
        ("mission", crate::mission::frames),
    ] {
        match part(dir) {
            Ok(mut v) => lines.append(&mut v),
            Err(e) => lines.push(format!("{name}: {e}")),
        }
    }
    let text = lines.join("\n") + "\n";
    std::fs::write(dir.join("motion-frames.txt"), &text)?;
    print!("{text}");
    Ok(())
}
/// `--warm-proof`: the shell's screens part (router + pre-warm, no bar or Dock), then a
/// press per screen; reports press -> window shown. Needs no other V2 shell or preview.
pub fn warm() -> Result<()> {
    use glass_sys::preview;
    if glass_sys::desktop::Fullscreen::default().active(&[])?
        || glass_sys::desktop::game_foreground()
    {
        return Err("stopped: a game or full-screen window".into());
    }
    let Some(shell) = preview::Shell::claim()? else {
        return Err("another V2 shell or preview runs".into());
    };
    std::thread::spawn(move || preview::resident_until(shell, crate::surface));
    let mut lines = vec![];
    for (id, name) in [(1, "apps"), (0, "spotlight")] {
        let start = Instant::now();
        while !preview::warm_live(name)? {
            if start.elapsed() > Duration::from_secs(5) {
                return Err("router did not start".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Mounted and parked: the pre-warm is done.
        while crate::PARKED.load(std::sync::atomic::Ordering::SeqCst) & (1 << id) == 0 {
            if start.elapsed() > Duration::from_secs(10) {
                return Err(format!("{name} never parked").into());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let warmed = start.elapsed();
        std::thread::sleep(Duration::from_millis(800));
        let input = dx::last_input()?;
        // First open after the pre-warm, then a second one (from the parked, cloaked window).
        for open in ["first open", "second open"] {
            let press = Instant::now();
            preview::trigger_live(name)?;
            let marks = loop {
                let marks = crate::marks(id);
                if marks[2].is_some_and(|t| t > press) {
                    break marks;
                }
                if press.elapsed() > Duration::from_secs(3) {
                    return Err(format!("{name} never showed").into());
                }
                std::thread::sleep(Duration::from_micros(200));
            };
            std::thread::sleep(Duration::from_millis(700));
            // Close it the way the shortcut does: a second press.
            preview::trigger_live(name)?;
            std::thread::sleep(Duration::from_millis(600));
            let ms = |a: Option<Instant>, b: Option<Instant>| match (a, b) {
                (Some(a), Some(b)) if b >= a => format!("{:.2}", (b - a).as_secs_f64() * 1000.),
                _ => "?".into(),
            };
            lines.push(format!(
                "{name} {open}: press -> shown {} ms (seen {}, settings+animations {}, show_menu {}); warm mount {} ms",
                ms(Some(press), marks[2]),
                ms(Some(press), marks[0]),
                ms(marks[0], marks[1]),
                ms(marks[1], marks[2]),
                warmed.as_millis(),
            ));
        }
        if dx::last_input()? != input {
            lines.push(format!("{name}: input during the run (result kept)"));
        }
    }
    let text = lines.join("\n") + "\n";
    std::fs::write("warm-proof.txt", &text)?;
    print!("{text}");
    preview::Surface::quit("apps");
    preview::Surface::quit("spotlight");
    Ok(())
}
#[test]
fn stats_ignore_rests_and_count_late_frames() {
    // 8.33 ms cadence, one 16.7 ms frame, one 500 ms rest.
    let t = [0, 83_333, 166_667, 333_333, 5_333_333, 5_416_667];
    let line = stats(&t, vec![1., 3.], 1, 0);
    assert!(
        line.contains("frames=6") && line.contains("late=1"),
        "{line}"
    );
    assert!(line.contains("worst_ms=16.667") && line.contains("handler_max_ms=3.00"));
}
