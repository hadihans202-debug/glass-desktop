//! Phase 7 Part C: volume and brightness HUDs, F6 screenshots and the thumbnail.
//!   --hud-preview --preview          next to V1: reads only; Ctrl+Alt+F6 instead of V1's F6
//!   --hud-preview --live             production behaviour (plain F6); only after V1 is retired
//!   --hud-preview --quit             stops a running preview
//!   --hud-preview --pictures <dir>   hidden renders on synthetic wallpapers (no screen capture)
//!   --hud-preview --perf             < 30 s on screen: rest CPU, memory, frames during fake changes
//!   --hud-preview --perf --rest      the 11 s rest measurement only; nothing is shown
mod hud;
mod keys;
mod logic;
mod look;
mod nudge;
mod osd;
mod popups;
mod shot;
mod sys;

use glass_sys::{desktop::Fullscreen, muted_talk::Tell};
use glass_ui::{Input, Kind as Window, Node, Paint, Preset, Ui, diagnostics};
use logic::{Arrival, F6, Kind, Level, Merge, Pill, Step};
use look::{Look, Settings};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use sys::Ev;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// `GlassV2.exe --hud-preview [args]`; no args = `--preview`.
pub fn run(args: &[String]) -> Result<()> {
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] | ["--preview"] => serve(true, None),
        ["--live"] => serve(false, None),
        ["--perf"] => serve(true, Some(true)),
        ["--perf", "--rest"] => serve(true, Some(false)),
        ["--perf", "--rest", "--live"] => run_rest_live(),
        ["--quit"] => sys::Exit::signal().map_err(Into::into),
        ["--pictures", dir] => pictures(Path::new(dir)),
        _ => Err(
            "usage: --hud-preview [--preview | --live | --quit | --perf | --pictures <dir>]".into(),
        ),
    }
}

struct Perf {
    rest: Option<(Instant, Duration)>,
    frames: Option<(u64, u64)>,
    worst: Duration,
    updates: u32,
}

/// Logs a per-event failure and goes on: only setup errors end the process.
fn ok<T>(what: &str, r: windows::core::Result<T>) -> Option<T> {
    r.map_err(|e| eprintln!("{what}: {e}")).ok()
}
/// The --live rest cost without changing anything: the popup hooks run and classify, nothing
/// is blanked, and F6 stays V1's (the preview key is used).
fn run_rest_live() -> Result<()> {
    WATCH_ONLY.set(true);
    serve(true, Some(false))
}
thread_local! { static WATCH_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

/// Settings > General "Volume click" (V1 Hud.Click): a soft click at each new volume, never
/// while muted or in a game, at most every 120 ms while a key is held. The key is read here
/// (at most once a second), so it works without a HUD restart.
#[derive(Default)]
struct Click {
    read: Option<(Instant, bool)>,
    last: Option<Instant>,
}
impl Click {
    fn due(&mut self, now: Instant, on: impl FnOnce() -> bool) -> bool {
        let on = match self.read {
            Some((t, on)) if now.saturating_duration_since(t) < Duration::from_secs(1) => on,
            _ => {
                let on = on();
                self.read = Some((now, on));
                on
            }
        };
        if !on
            || self
                .last
                .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_millis(120))
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}
/// Off unless set: V1's default.
fn click_on() -> bool {
    glass_sys::settings_text()
        .lines()
        .filter_map(|l| l.split_once('='))
        .any(|(k, v)| k.trim() == "volume_click" && matches!(v.trim(), "1" | "true" | "on"))
}
fn click_sound() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    let Some(win) = std::env::var_os("windir") else {
        return;
    };
    let wav = Path::new(&win).join(r"Media\Windows Navigation Start.wav");
    // SAFETY: an async play of a system WAV by path; Windows copies the name before returning.
    unsafe {
        let _ = PlaySoundW(
            &windows::core::HSTRING::from(wav.as_os_str()),
            None,
            SND_ASYNC | SND_FILENAME | SND_NODEFAULT,
        );
    }
}
#[test]
fn volume_click_is_paced() {
    let t = Instant::now();
    let mut c = Click::default();
    assert!(c.due(t, || true));
    assert!(!c.due(t + Duration::from_millis(60), || unreachable!()));
    assert!(c.due(t + Duration::from_millis(130), || unreachable!()));
    // Re-read after a second: switched off in Settings meanwhile.
    assert!(!c.due(t + Duration::from_millis(1200), || false));
    assert!(!Click::default().due(t, || false));
}

/// `perf`: Some(on_screen) runs the measurement script (Some(false): rest only, nothing shown).
fn serve(preview: bool, perf: Option<bool>) -> Result<()> {
    let ui = Ui::new()?;
    let Some(exit) = sys::Exit::new()? else {
        return Err("a preview is already running (p7-hud --quit)".into());
    };
    let settings = Settings::load();
    // The Glass slider's saved value. A drag arrives as a message; the file, when saved, by
    // event: neither restarts the HUD or polls.
    glass_sys::tint::load();
    let live = !preview && perf.is_none();
    let dir = live.then(glass_core::settings_dir).flatten();
    let _glass = (dir.as_ref())
        .and_then(|d| glass_sys::preview::Changes::new(d, glass_sys::tint::load).ok());
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let tone = glass_sys::preview::wallpaper_tone().unwrap_or(0xffcccccc);
    let look = Look::new(&settings, tone).worn(glass_ui::Tone::windows());
    let hud_motion = |kind| settings.hud_motion(kind);
    let shot_motion = settings.motion(Preset::Default, "screenshot");
    let (tx, rx) = mpsc::channel();
    let wake: sys::Wake = Arc::new(glass_sys::preview::wake());
    sys::watch_volume(tx.clone(), wake.clone(), false);
    sys::watch_volume(tx.clone(), wake.clone(), true);
    sys::watch_brightness(tx.clone(), wake.clone());
    sys::watch_power(tx.clone(), wake.clone());
    sys::watch_keyboard(tx.clone(), wake.clone());
    sys::watch_light_keys(tx.clone(), wake.clone());
    // "You're muted" (nudge.rs). It asks its switch again whenever the settings are saved.
    let (notify, signal) = (tx.clone(), wake.clone());
    let muted_talk = live
        .then(|| {
            glass_sys::muted_talk::Listener::start(move |tell| {
                let _ = notify.send(Ev::MutedTalk(tell));
                signal();
            })
        })
        .flatten();
    let _switch = (muted_talk.as_ref().zip(dir.as_ref()))
        .and_then(|(m, d)| glass_sys::preview::Changes::new(d, m.looker()).ok());
    // Production only: Windows' and G-Helper's own popups give way to this HUD. Dropped on
    // any exit (also a panic): every popup gets its area back.
    let (notify, signal) = (tx.clone(), wake.clone());
    let popups = popups::Popups::start(
        match (preview, WATCH_ONLY.get()) {
            (_, true) => popups::Mode::Watch,
            (true, _) => popups::Mode::Off,
            (false, _) => popups::Mode::Live,
        },
        move |at, visible| {
            let _ = notify.send(Ev::MicSource(at, visible));
            signal();
        },
    );
    let mut mic_at = None;
    let mut pending_mic = logic::PendingMic::default();
    let mut power_at: Option<Instant> = None;
    let thumbs = settings.on("screenshot_thumb");
    let msgs = sys::Messages::new(thumbs)?;
    msgs.light_keys();
    let key = logic::hotkey(preview);
    let f6_on = settings.on("key_f6");
    let mut held = f6_on && msgs.hotkey(true, key);
    let mut want = true;
    if f6_on && !held {
        eprintln!("F6: the key is held by another app; tried again on the next window change");
    }
    // V1's capture shortcut (key_shot, on unless 0): the Capture mode and Timer of Settings >
    // Screenshots. Re-read at each window change, so the switch needs no HUD restart.
    let shot_key = logic::shot_key(preview);
    let shot_on = || glass_sys::quick::value(&glass_sys::settings_text(), "key_shot") != Some("0");
    let mut shot_switch = shot_on();
    let mut shot_held = shot_switch && msgs.hotkey_id(2, true, shot_key);
    let mut shot_at: Option<(Instant, logic::Capture)> = None;
    let mut launched: Option<Instant> = None;
    let _foreground = sys::foreground_hook();
    let sharex = sys::ShareX::find();
    if thumbs {
        use glass_sys::shot_folders;
        // The HUD never rests: a screenshot taken in a game is only not shown.
        let watch = |dir, deep, lightshot| {
            let (tx, wake) = (tx.clone(), wake.clone());
            shot_folders::watch_folder(dir, deep, lightshot, Default::default(), move |path| {
                let _ = tx.send(Ev::File(path.to_string_lossy().into()));
                wake();
            });
        };
        if let Some(dir) = shot_folders::screenshots() {
            let _ = std::fs::create_dir_all(&dir);
            watch(dir, false, false);
        }
        if let Some(dir) = shot_folders::lightshot_folder() {
            watch(dir, false, true);
        }
        if let Some(dir) = sharex.as_ref().map(sys::ShareX::folder) {
            let _ = std::fs::create_dir_all(&dir);
            watch(dir, true, false);
        }
    }
    let games = settings.games();
    let mut fullscreen = Fullscreen::default();
    let mut full_now = || fullscreen.active(&games).unwrap_or(false);
    let mut pill = Pill::default();
    let mut click = Click::default();
    // Made once at start and reused (V1 had to pre-warm its pill: the first key was late).
    let mut hud = hud::Hud::new(&ui, look)?;
    hud.roll = !settings.motion(Preset::Snappy, "hud_roll").instant;
    // In a game: G-Helper-style feedback for a key just pressed (osd.rs), made hidden now.
    let mut game_osd = osd::GameOsd::new()?;
    let mut hud_input = Input::default();
    let mut pages_at = None;
    let mut trim_at = Some(Instant::now() + Duration::from_secs(5));
    let mut thumb: Option<shot::Thumb<'_>> = None;
    let mut nudge: Option<nudge::Nudge<'_>> = None;
    let mut merge = Merge::default();
    let mut retry: Option<(PathBuf, u8, Instant)> = None;
    let mut recheck: Option<Instant> = None;
    let mut perf_state = Perf {
        rest: None,
        frames: None,
        worst: Duration::ZERO,
        updates: 0,
    };
    if let Some(on_screen) = perf {
        perf_script(tx.clone(), wake.clone(), on_screen);
    }
    let start_input = diagnostics::last_input()?;
    loop {
        // The pill takes no clicks and is first; then the thumbnail, the nudge last.
        let thumb_slot = usize::from(thumb.is_some());
        let event = {
            let indicator = (&mut hud_input, &mut hud.host, &[][..]);
            let card = (thumb.as_mut()).map(|t| (&mut t.input, &mut t.host, &t.keys[..]));
            let told = (nudge.as_mut()).map(|n| (&mut n.input, &mut n.host, &nudge::KEYS[..]));
            let mut hosts: Vec<_> = [Some(indicator), card, told]
                .into_iter()
                .flatten()
                .collect();
            Input::pump(&mut hosts)?
        };
        if exit.set() {
            break;
        }
        let now = Instant::now();
        if perf == Some(true) && diagnostics::last_input()? != start_input {
            return Err("perf run stopped: the owner used the keyboard or mouse".into());
        }
        // A game in front: F6 goes back to it, and nothing of ours stays on top of it.
        let moved = sys::take_foreground();
        if moved || recheck.is_some_and(|t| now >= t) {
            let full = full_now();
            if !full && let Some(m) = &muted_talk {
                m.front_changed();
            }
            want = logic::hold_f6(full, &sys::foreground_exe());
            // (A full-screen film in any player is not a game.)
            let game = full && glass_sys::desktop::game_holds_screen();
            recheck = logic::look_again(moved, full, game).map(|wait| now + wait);
            if f6_on && want != held {
                let ok = msgs.hotkey(want, key);
                held = if want { ok } else { !ok };
            }
            if moved {
                shot_switch = shot_on();
            }
            if let Some(on) = logic::shot_step(shot_switch, want, shot_held) {
                let ok = msgs.hotkey_id(2, on, shot_key);
                shot_held = if on { ok } else { !ok };
            }
            // Only exclusive fullscreen gives the popups back; in a borderless game the
            // feedback below replaces them.
            let exclusive = full && osd::exclusive();
            game_osd.keep_borderless(full, exclusive);
            if let Some(p) = &popups {
                p.game(exclusive);
            }
            if full {
                if pill.hide() {
                    let instant = glass_ui::Motion {
                        instant: true,
                        ..hud_motion(Kind::Volume)
                    };
                    ok("HUD", hud.away(instant));
                }
                (thumb, nudge) = (None, None);
            }
        }
        // Wanted but taken by another app: tried again every 2 s (V1).
        if f6_on && want && !held && recheck.is_none() {
            recheck = Some(now + Duration::from_secs(2));
        }
        let mut pressed = sys::take_hotkey();
        // A picker can remain open well beyond the startup debounce.
        // Check external overlays only on a capture request, never per tick.
        let due = shot_at.is_some_and(|(at, _)| now >= at);
        if pressed & 6 != 0 || due {
            let (keys, cancel) = logic::capture_requests(
                pressed,
                launched.map(|t| now.saturating_duration_since(t)),
                glass_sys::desktop::capture_overlay(),
            );
            pressed = keys;
            if cancel {
                shot_at = None;
            }
        }
        // The capture shortcut: nothing in a game (V1); else its mode, after its timer.
        // shortcut: no countdown is shown during the timer (V1 counted down in its toolbar).
        if pressed & 4 != 0 && logic::hold_f6(full_now(), &sys::foreground_exe()) {
            let (mode, timer) = logic::capture(&glass_sys::settings_text());
            shot_at = Some((now + Duration::from_secs(timer), mode));
        }
        if shot_at.is_some() && !logic::hold_f6(full_now(), &sys::foreground_exe()) {
            shot_at = None;
        }
        if let Some((at, mode)) = shot_at
            && now >= at
        {
            shot_at = None;
            (launched, thumb) = (Some(now), None);
            let sharex = sharex.as_ref().filter(|s| s.usable());
            let by = if mode == logic::Capture::Scrolling
                && glass_sys::preview::launch_surface("scroll-shot").is_ok()
            {
                "Glass"
            } else if (sharex.zip(mode.sharex())).is_some_and(|(s, action)| s.run(&[action])) {
                "ShareX"
            } else {
                sys::shell_open(mode.snip());
                "Windows"
            };
            eprintln!("capture shortcut: {mode:?} ({by})");
        }
        if pressed & 2 != 0 {
            let game = !logic::hold_f6(full_now(), &sys::foreground_exe());
            let f6 = logic::f6(game, sharex.as_ref().is_some_and(sys::ShareX::usable));
            if f6 != F6::Ignore {
                // The last thumbnail (topmost, bottom right) is not left over the region picker.
                (launched, thumb) = (Some(now), None);
            }
            match f6 {
                // The game went fullscreen after the last check: the key is let go and this
                // press handed on to it.
                F6::Ignore => {
                    eprintln!("F6: a game is in front, handed back");
                    if msgs.hotkey(false, key) {
                        held = false;
                    }
                    want = false;
                    sys::send_f6();
                }
                F6::ShareX
                    if sharex
                        .as_ref()
                        .is_some_and(|s| s.run(&["-RectangleRegion"])) =>
                {
                    eprintln!("F6: ShareX region requested")
                }
                F6::ShareX | F6::Snip => {
                    eprintln!("F6: Windows' own capture");
                    sys::shell_open("ms-screenclip:");
                }
            }
        }
        if sys::take_clipboard()
            && thumbs
            && sys::clipboard_from_tool()
            && !full_now()
            && !glass_sys::desktop::capture_overlay()
            && let Some(clip) = sys::read_clipboard(msgs.0)
        {
            let picture = sys::clip_picture(&clip);
            if logic::clipboard_arrival(&mut merge, now, picture.is_ok()) == Arrival::Show
                && let Ok(p) = picture
            {
                drop(thumb.take()); // the newest replaces the one before
                let made = shot::Thumb::new(&ui, &look, &p, None, Some(clip), shot_motion);
                thumb = ok("thumbnail", made);
            }
        }
        let mut arrived = vec![];
        for ev in rx.try_iter() {
            match ev {
                Ev::Device(name) => hud.device(name),
                Ev::MutedTalk(Tell::Failed)
                    if !full_now() && !glass_sys::desktop::capture_overlay() =>
                {
                    let made = nudge::Nudge::new(&ui, &look, true, hud_motion(Kind::Mic));
                    nudge = ok("nudge", made.and_then(|mut n| n.show(now).map(|()| n)));
                }
                Ev::MutedTalk(Tell::Talking) if !full_now() => {
                    // (no card over a capture picker: it would take a click meant for it)
                    if !glass_sys::desktop::capture_overlay() {
                        let made = nudge::Nudge::new(&ui, &look, false, hud_motion(Kind::Mic));
                        nudge = ok("nudge", made.and_then(|mut n| n.show(now).map(|()| n)));
                    }
                    glass_sys::muted_talk::tell_island();
                }
                Ev::MutedTalk(_) => {
                    if let Some(n) = &mut nudge {
                        ok("nudge", n.away());
                    }
                }
                Ev::Power(plugged) => {
                    power_at = Some(now);
                    if live && !logic::charger_pill(plugged, &glass_sys::settings_text()) {
                        // An "On battery" pill still up would say the opposite of the card.
                        if pill.shown.is_some_and(|l| l.kind == Kind::Charger) && pill.hide() {
                            ok("HUD", hud.away(hud_motion(Kind::Charger)));
                        }
                    } else if let Some(p) = sys::battery_percent() {
                        let level = Level {
                            kind: Kind::Charger,
                            value: f32::from(p) / 100.,
                            flag: plugged,
                        };
                        let _ = tx.send(Ev::Level(level));
                    }
                }
                Ev::MicSource(at, visible) => {
                    pending_mic.answer(at, visible);
                    if !visible {
                        continue;
                    }
                    if mic_at == Some(at) {
                        mic_at = None;
                        game_osd.dismiss_mic(at);
                        if pill.shown.is_some_and(|l| l.kind.ghelper_key()) && pill.hide() {
                            ok(
                                "HUD",
                                hud.away(glass_ui::Motion {
                                    instant: true,
                                    ..hud_motion(Kind::Mic)
                                }),
                            );
                        }
                    }
                }
                Ev::Level(level) => {
                    let at = Instant::now();
                    mic_at = level.kind.ghelper_key().then_some(at);
                    pending_mic = logic::PendingMic::default();
                    // A plug-in's own brightness / keyboard-light switch is not a key press.
                    let since = power_at.map(|t| now.saturating_duration_since(t));
                    let full = full_now();
                    // Let the worker verify the actual mask before the first
                    // desktop frame of a key G-Helper answers too. Borderless and exclusive
                    // games retain their separate OSD and hand-back paths.
                    if level.kind.ghelper_key()
                        && !logic::after_power(level.kind, since)
                        && !preview
                        && !full
                        && let Some(p) = &popups
                    {
                        p.changed(at, level.kind);
                        pending_mic = logic::PendingMic::new(at, level);
                        continue;
                    }
                    let pressed = osd::since_input().min(sys::since_light_key());
                    if full
                        && logic::game_osd(level.kind, osd::exclusive(), pressed, since)
                        && ok("game feedback", game_osd.show(level, at)).is_some()
                        && let Some(p) = &popups
                    {
                        p.changed(at, level.kind);
                    }
                    let blocked = full || logic::after_power(level.kind, since);
                    if level.kind == Kind::Volume
                        && !level.flag
                        && !blocked
                        && !preview
                        && perf.is_none()
                        && click.due(now, click_on)
                    {
                        click_sound();
                    }
                    let began = Instant::now();
                    let step =
                        pill.change(level, now, blocked || glass_sys::desktop::capture_overlay());
                    if let Some(level) = pill.shown.filter(|_| step != Step::Ignore) {
                        let shown = hud.set(&ui, level, step == Step::Show, hud_motion(level.kind));
                        if ok("HUD", shown).is_some()
                            && let Some(p) = &popups
                        {
                            p.changed(at, level.kind);
                        }
                    }
                    perf_state.worst = perf_state.worst.max(began.elapsed());
                    perf_state.updates += 1;
                }
                // Our own save of a clipboard shot is not a new screenshot.
                Ev::File(path) if thumbs && !sys::our_save(Path::new(&path)) => {
                    arrived.push(PathBuf::from(path))
                }
                Ev::File(_) => {}
                Ev::Synthetic => {
                    let made =
                        shot::Thumb::new(&ui, &look, &shot::synthetic(), None, None, shot_motion);
                    thumb = ok("thumbnail", made);
                }
                Ev::Post(g, x, y) => {
                    if let Some(t) = &thumb {
                        let g = [
                            diagnostics::Gesture::Press,
                            diagnostics::Gesture::Hover,
                            diagnostics::Gesture::Release,
                        ][g as usize % 3];
                        diagnostics::post_fixture(&t.host, g, x, y)?;
                    }
                }
                Ev::Mark(3) => println!("swipe right dismissed the thumbnail: {}", thumb.is_none()),
                Ev::Mark(step) => perf_mark(step, &mut perf_state)?,
                Ev::Quit => return perf_report(&perf_state),
            }
        }
        if let Some(level) = pending_mic.take(now)
            && !full_now()
            && !osd::exclusive()
        {
            let step = pill.change(level, now, glass_sys::desktop::capture_overlay());
            if step != Step::Ignore {
                ok(
                    "HUD",
                    hud.set(&ui, level, step == Step::Show, hud_motion(level.kind)),
                );
            }
        }
        for path in arrived {
            match merge.file(now, &path.to_string_lossy()) {
                Arrival::Attach => {
                    if let Some(t) = thumb.as_mut().filter(|t| !t.leaving()) {
                        t.attach(path)
                    }
                }
                Arrival::Show if !full_now() => retry = Some((path, 6, now)),
                _ => {}
            }
        }
        // A new file may still be being written: tried up to 6 times, 300 ms apart.
        if let Some((path, tries, at)) = retry.take() {
            if now < at {
                retry = Some((path, tries, at));
            } else if glass_sys::desktop::capture_overlay() {
                // (a picker is up: the thumbnail waits, or it would lie over it)
                retry = Some((path, tries, now + Duration::from_millis(300)));
            } else if let Ok(p) = sys::file_picture(&path) {
                drop(thumb.take());
                let made = shot::Thumb::new(&ui, &look, &p, Some(path), None, shot_motion);
                thumb = ok("thumbnail", made);
            } else if tries > 1 {
                retry = Some((path, tries - 1, now + Duration::from_millis(300)));
            }
        }
        // The HUD takes no input (click-through): the thumbnail's events, and the nudge's.
        let sent_to = |slot| event.filter(|e| slot > 0 && e.0 == slot).map(|e| e.1);
        let thumb_event = sent_to(thumb_slot);
        if let Some(n) = &mut nudge {
            let answer = ok("nudge", n.event(sent_to(thumb_slot + 1), now));
            match (answer, &muted_talk) {
                (Some(nudge::Answer::Unmute), Some(m)) => m.unmute(),
                (Some(nudge::Answer::Dismissed), Some(m)) => m.dismissed(),
                _ => {}
            }
            // Dropped once its exit has landed, or when it cannot be drawn.
            if answer.is_none() || n.gone() {
                nudge = None;
            }
        }
        if let Some(t) = &mut thumb {
            let stays = ok("thumbnail", t.event(thumb_event)).unwrap_or(false);
            merge.leaving = t.leaving();
            if !stays {
                merge.leaving = true;
                thumb = None;
            }
        }
        if pill.expired(now) {
            let motion = hud_motion(pill.shown.map_or(Kind::Volume, |l| l.kind));
            ok("HUD", hud.away(motion));
        }
        hud.tick();
        game_osd.tick(now);
        // Release upload scratch space once after a burst. Preserve the warm
        // host for the next key and never trim during a transition.
        if pill.until.is_some()
            || hud.closing.is_some()
            || thumb.is_some()
            || nudge.is_some()
            || game_osd.next(now).is_some()
            || retry.is_some()
            || shot_at.is_some()
        {
            pages_at = None;
            trim_at = Some(now + Duration::from_secs(5));
        } else if trim_at.is_some_and(|at| now >= at) {
            trim_at = None;
            ui.trim_closed_panel();
            if !preview {
                pages_at = Some(now + Duration::from_secs(glass_sys::memory::QUIET_SECS));
            }
        } else if pages_at.is_some_and(|at| now >= at) {
            if u64::from(sys::idle_ms()) < glass_sys::memory::QUIET_SECS * 1000
                || game_osd.next(now).is_some()
                || retry.is_some()
                || shot_at.is_some()
                || full_now()
                || glass_sys::desktop::game_foreground()
                || glass_sys::mission::glass_in_front()
            {
                pages_at = Some(now + Duration::from_secs(glass_sys::memory::QUIET_SECS));
            } else {
                pages_at = None;
                if glass_sys::sample().is_ok_and(|s| s.resident > 20_000_000) {
                    let _ = glass_sys::memory::trim_own_pages();
                }
            }
        }
        let wait = [
            pages_at,
            trim_at,
            pending_mic.deadline(),
            game_osd.next(now),
            pill.until,
            hud.closing.as_ref().map(|done| now + done.left()),
            recheck,
            retry.as_ref().map(|r| r.2),
            shot_at.map(|s| s.0),
        ]
        .into_iter()
        .flatten()
        .map(|t| t.saturating_duration_since(now))
        .chain(thumb.as_ref().map(shot::Thumb::wait))
        .chain(nudge.as_ref().map(|n| n.wait(now)))
        .min()
        .unwrap_or(Duration::from_secs(60));
        if event.is_none() {
            Input::wait_events(Some(&hud.host), &[exit.0], wait)?;
        }
    }
    Ok(())
}

// ---- --perf: fake level changes and the synthetic thumbnail (the system is not changed)

fn perf_script(tx: mpsc::Sender<Ev>, wake: sys::Wake, on_screen: bool) {
    std::thread::spawn(move || {
        let send = |e: Ev| {
            let _ = tx.send(e);
            wake();
        };
        std::thread::sleep(Duration::from_secs(1));
        send(Ev::Mark(0));
        std::thread::sleep(Duration::from_secs(10));
        send(Ev::Mark(1));
        if !on_screen {
            send(Ev::Quit);
            return;
        }
        // A held volume key (30 per second), then brightness, then mute.
        for i in 0..60 {
            send(Ev::Level(Level {
                kind: Kind::Volume,
                value: 0.2 + i as f32 / 100.,
                flag: false,
            }));
            std::thread::sleep(Duration::from_millis(33));
        }
        for i in 0..16 {
            send(Ev::Level(Level {
                kind: Kind::Brightness,
                value: i as f32 / 16.,
                flag: false,
            }));
            std::thread::sleep(Duration::from_millis(60));
        }
        send(Ev::Level(Level {
            kind: Kind::Volume,
            value: 0.6,
            flag: true,
        }));
        std::thread::sleep(Duration::from_secs(2));
        send(Ev::Synthetic);
        std::thread::sleep(Duration::from_millis(1500));
        // Swipe it away with messages posted to our own window (the real pointer never moves).
        send(Ev::Post(0, 100, 70));
        for dx in [20, 60, 110, 160, 200] {
            std::thread::sleep(Duration::from_millis(16));
            send(Ev::Post(1, 100 + dx, 72));
        }
        send(Ev::Post(2, 300, 72));
        std::thread::sleep(Duration::from_millis(600));
        send(Ev::Mark(3));
        std::thread::sleep(Duration::from_secs(1));
        send(Ev::Mark(2));
        send(Ev::Quit);
    });
}
fn perf_mark(step: u8, p: &mut Perf) -> Result<()> {
    let s = glass_sys::sample()?;
    match step {
        0 => p.rest = Some((Instant::now(), s.cpu)),
        1 => {
            if let Some((at, cpu)) = p.rest {
                let wall = at.elapsed().as_secs_f64();
                println!(
                    "rest: {:.3} % of one core over {:.1} s, private working set {:.1} MB",
                    (s.cpu - cpu).as_secs_f64() / wall * 100.,
                    wall,
                    s.private_working_set as f64 / 1048576.
                );
            }
            p.frames = Some(diagnostics::presentation_counts()?);
        }
        _ => {
            if let Some((m, d)) = p.frames {
                let (m2, d2) = diagnostics::presentation_counts()?;
                println!(
                    "animations: DWM frames missed {} dropped {} (whole desktop, ~12 s)",
                    m2 - m,
                    d2 - d
                );
            }
            println!(
                "peak commit {:.1} MB, private working set {:.1} MB",
                s.peak_commit as f64 / 1048576.,
                s.private_working_set as f64 / 1048576.
            );
        }
    }
    Ok(())
}
fn perf_report(p: &Perf) -> Result<()> {
    println!(
        "HUD: {} level changes, worst handler {:.2} ms (tree update + springs)",
        p.updates,
        p.worst.as_secs_f64() * 1000.
    );
    Ok(())
}

// ---- --pictures: hidden renders, synthetic wallpapers and picture only

fn pictures(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let ui = Ui::new_proof()?;
    let quiet = glass_ui::Motion {
        preset: Preset::Default,
        fade: false,
        live: false,
        instant: true,
        speed: 1.,
    };
    let mut full = Fullscreen::default();
    let mut count = 0;
    // The in-game key feedback (GDI, no window).
    for scale in [1., 2.] {
        for (name, kind, value, flag) in [
            ("mic-muted", Kind::Mic, 0., true),
            ("volume-70", Kind::Volume, 0.7, false),
            ("keyboard-med", Kind::Keyboard, 2. / 3., false),
            ("mode-turbo", Kind::Mode, 0.5, false),
        ] {
            let p = osd::render(Level { kind, value, flag }, scale)?;
            let file = dir.join(format!("game-feedback-{}-{name}.png", scale * 100.));
            diagnostics::png(&file, p.w as u32, p.h as u32, p.pixels().to_vec())?;
            count += 1;
        }
    }
    for dpi in [100, 200] {
        for (wall, bg, colour) in [
            ("bright", 0xfff7eacc, "clear"),
            ("dark", 0xff182233, "clear"),
            ("dark", 0xff182233, "ocean"),
            ("bright", 0xfff7eacc, "ocean"),
        ] {
            let look = Look {
                wash: glass_core::glass_color(colour),
                frosted: false,
                tone: bg,
            };
            let level = |kind, value, flag| Level { kind, value, flag };
            let mut faces: Vec<(String, Option<Level>)> = vec![];
            if colour == "clear" {
                for v in [0., 0.35, 0.7, 1.] {
                    faces.push((
                        format!("volume-{}", (v * 100.) as u32),
                        Some(level(Kind::Volume, v, false)),
                    ));
                }
                faces.push(("volume-muted".into(), Some(level(Kind::Volume, 0.6, true))));
                for v in [0.25, 0.8] {
                    faces.push((
                        format!("brightness-{}", (v * 100.) as u32),
                        Some(level(Kind::Brightness, v, false)),
                    ));
                }
                faces.push(("mic-muted".into(), Some(level(Kind::Mic, 0., true))));
                faces.push(("mic-on".into(), Some(level(Kind::Mic, 0., false))));
                faces.push((
                    "keyboard-med".into(),
                    Some(level(Kind::Keyboard, 2. / 3., false)),
                ));
                for (name, ..) in logic::MODES {
                    let value = logic::mode_value(name).unwrap_or(0.);
                    faces.push((
                        format!("mode-{}", name.replace(' ', "-").to_lowercase()),
                        Some(level(Kind::Mode, value, false)),
                    ));
                }
                faces.push((
                    "charger-plugged-80".into(),
                    Some(level(Kind::Charger, 0.8, true)),
                ));
                faces.push((
                    "charger-battery-45".into(),
                    Some(level(Kind::Charger, 0.45, false)),
                ));
                faces.push(("thumbnail".into(), None));
            } else {
                faces.push(("volume-70".into(), Some(level(Kind::Volume, 0.7, false))));
                faces.push(("thumbnail".into(), None));
            }
            for (name, level) in faces {
                if full.active(&[])? {
                    return Err("stopped: a fullscreen window is in front".into());
                }
                let face = match level {
                    Some(l) => hud::face(&ui, &look, l, Some("Speakers (Realtek(R) Audio)"))?,
                    None => shot::tree(&ui, &look, &shot::synthetic(), false, true)?,
                };
                let (w, h) = face.size();
                let (w, h) = (w + 48, h + 48);
                let tree = Node::leaf(w, h, Paint::Empty)?
                    .transparent()
                    .with_children(vec![(0, 0, look::rect(w, h, bg, 0.)?), (24, 24, face)])?;
                let host = ui.host(Window::Bar, &tree, dpi, false)?;
                if let Some(l) = level {
                    hud::Parts::new(&host, l)?.apply(&host, l, quiet)?;
                } else {
                    // Hovered over Copy: the x and the pill shown, Copy lit.
                    host.seed(shot::DELETE_HI, 1., 0.)?;
                }
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(30) {
                    Input::pump(&mut [])?;
                    Input::wait(&host, Duration::from_millis(10))?;
                }
                let mut observer = diagnostics::Observer::proof(&host)?;
                let file = dir.join(format!("{wall}-{colour}-{dpi}-{name}.png"));
                let mut saved = false;
                for _ in 0..60 {
                    Input::pump(&mut [])?;
                    Input::wait(&host, Duration::from_millis(12))?;
                    if observer.save_fixture(&file)? {
                        saved = true;
                        break;
                    }
                }
                if !saved {
                    return Err("no frame for a picture".into());
                }
                count += 1;
            }
        }
    }
    println!("pictures={count}");
    Ok(())
}

#[test]
fn hud_matches_the_spec_and_the_shared_tint() -> windows::core::Result<()> {
    let ui = Ui::new_proof()?;
    for (tone, colour) in [(0xfff7eacc, "clear"), (0xff182233, "ocean")] {
        let look = Look {
            wash: glass_core::glass_color(colour),
            frosted: false,
            tone,
        };
        let m = glass_ui::Material {
            wash: look.wash,
            frosted: false,
            squircle: true,
            active: true,
        };
        let face = hud::face(
            &ui,
            &look,
            Level {
                kind: Kind::Volume,
                value: 0.5,
                flag: false,
            },
            None,
        )?;
        assert_eq!(face.size(), (hud::W, hud::H), "230 x 50 DIP");
        let row = &face.children()[0];
        let track = row
            .children()
            .iter()
            .find(|n| n.size() == (hud::TRACK, 6))
            .expect("a 118 x 6 track");
        assert_eq!(track.origin().0 + hud::TRACK + 10 + 36 + 16, hud::W);
        let fill = glass_core::glass_fill(look.wash, tone, false);
        let tints = diagnostics::tint_samples(&face, m);
        // The same colour at the strength of the one slider.
        let shown = fill & 0xffffff | u32::from(glass_ui::plate_alpha(100, false)) << 24;
        assert!(!tints.is_empty() && tints.iter().all(|&t| t == shown));
        let card = shot::tree(&ui, &look, &shot::synthetic(), true, true)?;
        assert!(diagnostics::tint_samples(&card, m).contains(&shown));
    }
    Ok(())
}
/// Nothing the HUD shows by itself may take the front (the banner that froze a game): the pill
/// and the thumbnail's kind of window are no-activate tool windows, made hidden, and making
/// them leaves the front where it was. The in-game feedback: osd.rs's own test.
/// B148: each way this loop shows a window by itself asks for a picker first.
#[test]
fn nothing_of_the_hud_comes_up_over_a_picker() {
    let source = include_str!("lib.rs").replace("\r\n", "\n");
    let from = &source[source.find("\nfn serve(").expect("serve")..];
    let run = &from[..from.find("\n// ---- --perf").expect("its end")];
    let asks = concat!("desktop::capture_", "overlay()");
    for (shows, ask) in [
        ("sys::read_clipboard(msgs.0)", asks),
        ("Ev::MutedTalk(Tell::Failed)", asks),
        ("nudge::Nudge::new(&ui, &look, false", asks),
        ("pill.change(level, now, blocked", asks),
        ("pill.change(level, now, glass", asks),
        ("sys::file_picture(&path)", asks),
    ] {
        let at = run.find(shows).expect(shows);
        let near = &run[at.saturating_sub(300)..(at + 200).min(run.len())];
        assert!(near.contains(ask), "{shows}");
    }
}
#[test]
fn unasked_windows_never_take_the_front() -> Result<()> {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let ui = Ui::new_proof()?;
    let look = Look {
        wash: glass_core::glass_color("clear"),
        frosted: false,
        tone: 0xff182233,
    };
    // SAFETY: a plain read of the front window.
    let front = unsafe { GetForegroundWindow() };
    let pill = hud::Hud::new(&ui, look)?;
    // shot::Thumb::new shows at once, so its window kind is made here hidden.
    let card = shot::tree(&ui, &look, &shot::synthetic(), false, true)?;
    let thumb = ui.host(Window::Bar, &card, 100, false)?;
    for h in [pill.host.hwnd(), thumb.hwnd()] {
        // SAFETY: style and visibility reads of our own window.
        let (ex, shown) = unsafe { (GetWindowLongW(h, GWL_EXSTYLE) as u32, IsWindowVisible(h)) };
        let want = WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0;
        assert_eq!(ex & want, want, "no-activate tool window");
        assert!(!shown.as_bool(), "made hidden");
    }
    // SAFETY: a plain read of the front window.
    assert_eq!(unsafe { GetForegroundWindow() }, front);
    Ok(())
}
/// P10 M1: the power-mode HUD (desktop pill, light and dark wallpaper) and the in-game
/// feedback, 100 %. `GLASS_PICTURES=<dir> cargo test -p hud mode_pictures -- --ignored`.
#[test]
#[ignore = "writes pictures"]
fn mode_pictures() -> Result<()> {
    let dir = PathBuf::from(std::env::var("GLASS_PICTURES")?);
    std::fs::create_dir_all(&dir)?;
    let ui = Ui::new_proof()?;
    let quiet = glass_ui::Motion {
        preset: Preset::Default,
        fade: false,
        live: false,
        instant: true,
        speed: 1.,
    };
    let mut n = 0;
    for (name, ..) in logic::MODES {
        let level = Level {
            kind: Kind::Mode,
            value: logic::mode_value(name).ok_or("mode")?,
            flag: false,
        };
        let file = name.replace(' ', "-").to_lowercase();
        for scale in [100, 200] {
            let p = osd::render(level, scale as f32 / 100.)?;
            let out = dir.join(format!("hud-game-mode-{file}-{scale}.png"));
            diagnostics::png(&out, p.w as u32, p.h as u32, p.pixels().to_vec())?;
            n += 1;
        }
        for (wall, bg) in [("light", 0xfff7eacc), ("dark", 0xff182233)] {
            let look = Look {
                wash: glass_core::glass_color("clear"),
                frosted: false,
                tone: bg,
            };
            let face = hud::face(&ui, &look, level, None)?;
            let (w, h) = face.size();
            let (w, h) = (w + 48, h + 48);
            let tree = Node::leaf(w, h, Paint::Empty)?
                .transparent()
                .with_children(vec![(0, 0, look::rect(w, h, bg, 0.)?), (24, 24, face)])?;
            let host = ui.host(Window::Bar, &tree, 100, false)?;
            hud::Parts::new(&host, level)?.apply(&host, level, quiet)?;
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(30) {
                Input::pump(&mut [])?;
                Input::wait(&host, Duration::from_millis(10))?;
            }
            let mut observer = diagnostics::Observer::proof(&host)?;
            let out = dir.join(format!("hud-mode-{file}-{wall}-100.png"));
            for _ in 0..60 {
                Input::pump(&mut [])?;
                Input::wait(&host, Duration::from_millis(12))?;
                if observer.save_fixture(&out)? {
                    n += 1;
                    break;
                }
            }
        }
    }
    assert_eq!(n, 20);
    Ok(())
}
/// A slider drag no longer restarts this process: it follows the settings file by event.
#[test]
fn the_hud_follows_the_settings_file() {
    let source = include_str!("lib.rs");
    assert!(source.contains(concat!("Changes::new(d, ", "glass_sys::tint::load)")));
}
/// The microphone's loudness is never read by a preview, a measurement or the pictures.
#[test]
fn only_the_real_hud_listens_for_muted_talk() {
    let source = include_str!("lib.rs");
    let at = source.find("let muted_talk = live").expect("gated");
    let start = concat!("Listener", "::start(");
    assert_eq!(source.matches(start).count(), 1);
    assert!(source[at..][..120].contains(start));
    assert!(source.contains(concat!("let live = !preview ", "&& perf.is_none();")));
}
