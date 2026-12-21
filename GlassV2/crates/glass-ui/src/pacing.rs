use std::time::Duration;
use windows::core::Result;

/// Pace CPU-driven animation only. Keep DwmFlush for actual presentation fences.
pub fn wait() -> Result<()> {
    thread_local! {static CLOCK: std::cell::RefCell<FrameClock> = Default::default();}
    CLOCK.with_borrow_mut(|clock| clock.step(None, std::time::Instant::now()))
}
// Pace active hover frames to the monitor rather than blocking the input
// thread until DWM finishes every queued surface. No timer while at rest.
#[derive(Default)]
pub struct FrameClock {
    display_generation: u64,
    next: Option<std::time::Instant>,
    mode: Option<(std::time::Instant, Duration)>,
}
// Windows reports the monitor mode in whole Hz. Use the compositor's
// fractional cadence only if it belongs to the same nominal mode.
fn hover_period(hz: u32, grid: Option<i64>) -> Duration {
    let nominal = Duration::from_secs_f64(1. / f64::from(hz));
    grid.and_then(|ticks| u64::try_from(ticks).ok())
        .and_then(|ticks| ticks.checked_mul(100))
        .map(Duration::from_nanos)
        .filter(|p| p.abs_diff(nominal) <= nominal / 100)
        .unwrap_or(nominal)
}
#[test]
fn hover_uses_fractional_cadence_but_never_a_stale_power_mode() {
    for hz in [119, 120] {
        assert_eq!(hover_period(hz, Some(83700)), Duration::from_micros(8370));
        assert_eq!(hover_period(hz, Some(166667)), hover_period(hz, None));
    }
    assert_eq!(hover_period(120, Some(97900)), hover_period(120, None));
    assert_eq!(hover_period(60, Some(83700)), hover_period(60, None));
    assert_eq!(
        hover_period(60, Some(166667)),
        Duration::from_nanos(16666700)
    );
    assert_eq!(hover_period(60, Some(i64::MAX)), hover_period(60, None));
}
// A short overrun must not shift the whole animation off the display grid.
// Rebase after idle or a long stall rather than scheduling catch-up frames.
fn hover_deadline(
    next: Option<std::time::Instant>,
    start: std::time::Instant,
    period: Duration,
) -> std::time::Instant {
    match next {
        Some(t) if t > start && t <= start + period => t,
        Some(t) if t <= start && start.duration_since(t) < period / 2 => t + period,
        _ => start + period,
    }
}
#[test]
fn hover_keeps_phase_after_small_overruns_and_rebases_after_idle() {
    let t = std::time::Instant::now();
    for p in [hover_period(120, Some(83700)), hover_period(60, None)] {
        let due = |now| hover_deadline(Some(t), now, p);
        assert_eq!(due(t - p / 2), t);
        assert_eq!(due(t + Duration::from_micros(300)), t + p);
        assert_eq!(due(t + p * 3), t + p * 4);
        assert_eq!(hover_deadline(None, t, p), t + p);
    }
}
// A hostless wait starts after the frame work, unlike Dock's pre-work timestamp.
// A late frame already paid its wait. Keep its phase for the following frame.
fn post_work_deadline(
    next: Option<std::time::Instant>,
    now: std::time::Instant,
    period: Duration,
) -> std::time::Instant {
    match next {
        Some(t) if now >= t && now.duration_since(t) < period => t,
        // Two deadlines crossed during frame work. Skip the stale tick without
        // charging a third interval or submitting a burst of catch-up frames.
        Some(t) if now >= t && now.duration_since(t) < 2 * period => t + period,
        _ => hover_deadline(next, now, period),
    }
}
#[test]
fn finished_frame_does_not_pay_a_second_period() {
    let t = std::time::Instant::now();
    for hz in [60, 120] {
        let p = hover_period(hz, None);
        let late = t + Duration::from_micros(670);
        assert_eq!(post_work_deadline(Some(t), late, p), t);
        assert_eq!(post_work_deadline(Some(t), late + p, p), t + p);
        assert_eq!(post_work_deadline(Some(t + p), late, p), t + p);
        assert_eq!(post_work_deadline(Some(t), t + p * 3, p), t + p * 4);
    }
}
impl FrameClock {
    fn sync_display(&mut self, generation: u64) {
        if self.display_generation != generation {
            self.display_generation = generation;
            self.mode = None;
            self.next = None;
        }
    }
    pub fn wait(&mut self, host: &crate::Host<'_>, start: std::time::Instant) -> Result<()> {
        self.step(Some(host), start)
    }
    fn step(&mut self, host: Option<&crate::Host<'_>>, start: std::time::Instant) -> Result<()> {
        self.sync_display(crate::display_generation());
        if self.mode.is_none_or(|(at, _)| {
            at.elapsed() >= Duration::from_secs(1)
                && self.next.is_none_or(|next| {
                    start.saturating_duration_since(next) > Duration::from_millis(100)
                })
        }) {
            let grid = crate::diagnostics::refresh_grid()
                .ok()
                .map(|(_, period, _)| period);
            let period = if let Some(host) = host {
                hover_period(crate::diagnostics::display_mode(host)?.hz, grid)
            } else {
                use windows::Win32::Graphics::Gdi::*;
                let mut mode = DEVMODEW {
                    dmSize: size_of::<DEVMODEW>() as u16,
                    ..Default::default()
                };
                // SAFETY: read the primary display's current mode into a sized output.
                if unsafe { EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut mode) }.as_bool()
                    && (20..=1000).contains(&mode.dmDisplayFrequency)
                {
                    hover_period(mode.dmDisplayFrequency, grid)
                } else {
                    return crate::flush_frame();
                }
            };
            self.mode = Some((start, period));
        }
        if let Some((_, period)) = self.mode {
            let deadline = if host.is_none() {
                post_work_deadline(self.next, start, period)
            } else {
                hover_deadline(self.next, start, period)
            };
            std::thread::sleep(deadline.saturating_duration_since(std::time::Instant::now()));
            self.next = Some(deadline + period);
        }
        Ok(())
    }
}

#[test]
fn display_change_discards_both_cached_period_and_deadline() {
    let mut clock = FrameClock::default();
    for (generation, hz) in [(0, 60), (1, 120)] {
        let now = std::time::Instant::now();
        let period = Duration::from_secs_f64(1. / f64::from(hz));
        clock.mode = Some((now, period));
        clock.next = Some(now + period);
        clock.sync_display(generation);
        assert!(clock.mode.is_some() && clock.next.is_some());
        clock.sync_display(generation + 1);
        assert!(clock.mode.is_none() && clock.next.is_none());
    }
}

#[test]
#[ignore = "Real display, calls only the CPU animation clock"]
fn live_animation_clock() -> Result<()> {
    let mut clock = FrameClock::default();
    let mut gaps = [0f64; 240];
    let mut last = std::time::Instant::now();
    clock.step(None, last)?;
    last = std::time::Instant::now();
    for gap in &mut gaps {
        clock.step(None, last)?;
        let now = std::time::Instant::now();
        *gap = now.duration_since(last).as_secs_f64() * 1000.;
        last = now;
    }
    gaps.sort_by(f64::total_cmp);
    let period = clock
        .mode
        .expect("display clock unavailable")
        .1
        .as_secs_f64()
        * 1000.;
    let late = gaps.iter().filter(|g| **g > period * 1.5).count();
    println!(
        "period_ms={period:.3} median={:.3} p95={:.3} max={:.3} late={late} under9={}",
        gaps[120],
        gaps[228],
        gaps[239],
        gaps.iter().filter(|g| **g < 9.).count()
    );
    assert_eq!(late, 0);
    Ok(())
}
