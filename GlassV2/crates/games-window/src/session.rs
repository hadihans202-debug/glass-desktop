//! Game sessions live outside the window: launching, watching a game, recording its play time,
//! giving the power mode back and noticing unlisted games (learn from play). Each runs on its
//! own thread and writes V2's games settings itself (`model::update`: fresh read, atomic write),
//! so closing the window loses nothing. The window only shows what is written here.
use crate::model::{self, Step, Title};
use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

/// What a session tells an open window. Never carries a title or path except an offer's program.
#[derive(Debug, PartialEq)]
pub enum Note {
    /// Play time, last start or the saved way back changed: reload settings.
    Changed,
    /// The game did not start. Recovery may still be pending.
    Failed,
    /// A fullscreen program that isn't listed was played for `seconds`, and has now quit.
    Offer(String, u32),
}
type Listener = Box<dyn Fn(Note) + Send>;
struct Service {
    watching: Mutex<BTreeSet<String>>,
    busy: AtomicUsize,
    learning: AtomicBool,
    listener: Mutex<Option<Listener>>,
}
static SERVICE: Service = Service {
    watching: Mutex::new(BTreeSet::new()),
    busy: AtomicUsize::new(0),
    learning: AtomicBool::new(false),
    listener: Mutex::new(None),
};
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
/// `%LOCALAPPDATA%\GlassV2\Games`: V2's games settings and cover cache.
pub fn dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"GlassV2\Games"))
}
fn tell(note: Note) {
    match (&*lock(&SERVICE.listener), note) {
        (Some(l), n) => l(n),
        // No window open: an offer waits for the next one.
        (None, Note::Offer(exe, s)) => {
            let windows = std::env::var("SystemRoot").unwrap_or_default();
            write(|p| remember_offer(p, &exe, s, &windows));
        }
        _ => {}
    }
}
/// The shell watches while no window is open, so an offer waits in the settings file.
fn remember_offer(
    p: &mut model::Prefs,
    exe: &str,
    secs: u32,
    windows: &str,
) -> std::io::Result<()> {
    if p.get("games_learn") == "0"
        || !model::worth(exe, secs.into(), false, &p.set_of("games_ignored"), windows)
    {
        return Ok(());
    }
    let mut rows = glass_core::decode(p.get("games_offers"), 2);
    rows.retain(|r| !r[0].eq_ignore_ascii_case(exe));
    rows.push(vec![exe.into(), secs.to_string()]);
    let old = rows.len().saturating_sub(8);
    p.set("games_offers", &glass_core::encode(&rows[old..]))
}
/// The oldest saved offer still `worth` asking about; it and those passed over are dropped.
pub(crate) fn take_offer(
    p: &mut model::Prefs,
    worth: impl Fn(&str, u32) -> bool,
) -> std::io::Result<Option<(String, u32)>> {
    let mut rows = glass_core::decode(p.get("games_offers"), 2).into_iter();
    let found = rows.by_ref().find_map(|r| {
        let secs = r[1].parse().ok()?;
        worth(&r[0], secs).then(|| (r[0].clone(), secs))
    });
    p.set(
        "games_offers",
        &glass_core::encode(&rows.collect::<Vec<_>>()),
    )?;
    Ok(found)
}
/// The open window's ears (`None` when it closes).
pub fn listen(l: Option<Listener>) {
    *lock(&SERVICE.listener) = l;
}
/// A game is being watched or a mode given back: a host process must stay until this is false.
pub fn busy() -> bool {
    SERVICE.busy.load(Ordering::Acquire) > 0
}
fn spawn(f: impl FnOnce() + Send + 'static) {
    SERVICE.busy.fetch_add(1, Ordering::AcqRel);
    std::thread::spawn(move || {
        f();
        SERVICE.busy.fetch_sub(1, Ordering::AcqRel);
    });
}
fn write(f: impl FnOnce(&mut model::Prefs) -> std::io::Result<()>) {
    // Settings that can't be written are skipped: the next run's watch starts clean.
    if let Some(d) = dir() {
        let _ = model::update(&d, f);
    }
}
type Receipt = (String, u8, u8);
static SERIAL: AtomicUsize = AtomicUsize::new(0);
static PLAN: Mutex<()> = Mutex::new(());
fn pending(dir: &std::path::Path) -> std::io::Result<Option<Receipt>> {
    model::update(dir, |p| Ok(model::parse_restore(p.get("games_restore"))))
}
// V1 resumed its game watch on restart. Match the installation folder
// (including launcher children), without persisting a path or rescanning disks.
// This hint can only delay recovery. The full receipt still controls ownership.
fn watch_hint(t: &Title) -> Option<u64> {
    let folder = t.folder.clone().or_else(|| t.program_folder())?;
    let folder = folder.trim_end_matches(['\\', '/']);
    if folder.len() < 3 {
        return None;
    }
    Some(crate::covers::fingerprint(
        &folder.replace('/', "\\").to_lowercase(),
    ))
}
fn receipt_hint(id: &str) -> Option<u64> {
    let (hint, _) = id.strip_prefix("watch:")?.split_once(':')?;
    u64::from_str_radix(hint, 16).ok()
}
fn watched_process(hint: u64, path: &str) -> bool {
    let path = path.to_lowercase();
    path.match_indices('\\')
        .any(|(i, _)| crate::covers::fingerprint(&path[..i]) == hint)
}
fn start_plan(
    dir: &std::path::Path,
    hint: Option<u64>,
    plan: u8,
    mode: impl FnOnce() -> Option<u8>,
    set: impl FnOnce(u8) -> bool,
) -> std::io::Result<Option<Receipt>> {
    let _guard = lock(&PLAN);
    let Some(current) = mode() else {
        return Ok(None);
    };
    if current == plan {
        return Ok(None);
    }
    // The first field is an ownership token. Legacy game keys still recover.
    let id = format!(
        "{}:{}:{}",
        std::process::id(),
        crate::app::now(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    );
    let id = match hint {
        Some(h) => format!("watch:{h:016x}:{id}"),
        None => id,
    };
    let (previous, back) = model::update(dir, |p| {
        let previous = p.get("games_restore").to_owned();
        let back = way_back(model::parse_restore(&previous), current);
        p.set("games_restore", &model::restore_text(&id, back, plan))?;
        Ok((previous, back))
    })?;
    let receipt = (id, back, plan);
    let saved = pending(dir);
    if saved.as_ref().is_ok_and(|r| r.as_ref() == Some(&receipt)) && set(plan) {
        Ok(Some(receipt))
    } else {
        replace_owned(dir, &receipt, &previous)?;
        saved.map(|_| None)
    }
}
fn replace_owned(dir: &std::path::Path, receipt: &Receipt, text: &str) -> std::io::Result<()> {
    model::update(dir, |p| {
        if model::parse_restore(p.get("games_restore")).as_ref() == Some(receipt) {
            p.set("games_restore", text)?;
        }
        Ok(())
    })
}

/// The mode to give back. A launch while another game's plan is still on keeps the
/// owner's original mode, not the first game's plan.
pub fn way_back(pending: Option<(String, u8, u8)>, current: u8) -> u8 {
    pending.map_or(current, |p| p.1)
}

/// Start `t` with its launch options and power plan. Live only: the window never calls this
/// in fixture mode. Returns at once; the session runs on its own thread.
pub fn play(t: Title, args: String, plan: Option<u8>) {
    let now = crate::app::now();
    write(|p| p.mark_started(&t.key, now));
    tell(Note::Changed);
    spawn(move || {
        let plan = plan.filter(|_| t.watchable());
        let switched = plan.and_then(|plan| {
            start_plan(
                &dir()?,
                watch_hint(&t),
                plan,
                crate::sys::mode,
                crate::sys::set_mode,
            )
            .ok()
            .flatten()
        });
        let (target, pass) = model::launch_target(&t, &args);
        let folder = t.program_folder();
        if !crate::sys::launch(&target, pass.as_deref(), folder.as_deref()) {
            tell(Note::Failed);
            if let Some(receipt) = switched {
                give_back(receipt)
            }
            return;
        }
        // V1's watching set: a second launch of a game already watched adds no second session.
        if t.watchable() && lock(&SERVICE.watching).insert(t.key.clone()) {
            if let Some((start, minutes)) = watch(&t) {
                write(|p| p.add_session(&t.key, start, minutes));
                tell(Note::Changed);
            }
            lock(&SERVICE.watching).remove(&t.key);
        }
        if let Some(receipt) = switched {
            give_back(receipt);
        }
    });
}
/// At Glass's start (not on window open): a mode still owed from before a restart.
pub fn resume_pending() {
    learn();
    let Some(d) = dir() else { return };
    let _guard = lock(&PLAN);
    let serial = SERIAL.load(Ordering::Relaxed);
    match pending(&d) {
        Ok(Some(receipt)) => spawn(move || give_back(receipt)),
        Ok(None) => {}
        Err(_) => spawn(move || {
            for _ in 0..6 {
                std::thread::sleep(Duration::from_secs(5));
                let guard = lock(&PLAN);
                if serial != SERIAL.load(Ordering::Relaxed) {
                    break;
                }
                if let Ok(row) = pending(&d) {
                    drop(guard);
                    if let Some(receipt) = row {
                        give_back(receipt)
                    }
                    break;
                }
            }
        }),
    }
}
fn give_back(receipt: Receipt) {
    let Some(d) = dir() else { return };
    let hint = receipt_hint(&receipt.0);
    let game_on = || {
        glass_sys::desktop::Fullscreen::default()
            .active(&[])
            .unwrap_or(true)
            || hint.is_some_and(|h| {
                // An empty Windows process snapshot means the query failed.
                let paths = crate::sys::processes();
                paths.is_empty() || paths.iter().any(|p| watched_process(h, p))
            })
    };
    if restore_loop(
        receipt.1,
        receipt.2,
        crate::sys::mode,
        game_on,
        crate::sys::set_mode,
        || pending(&d).map(|r| r.as_ref() == Some(&receipt)),
        || std::thread::sleep(Duration::from_secs(10)),
    ) {
        let _guard = lock(&PLAN);
        let _ = replace_owned(&d, &receipt, "");
    }
    tell(Note::Changed);
}
/// Serialize one ownership check and hardware action at a time, never the wait.
pub fn restore_loop(
    back: u8,
    plan: u8,
    mode: impl Fn() -> Option<u8>,
    game_on: impl Fn() -> bool,
    set: impl Fn(u8) -> bool,
    mine: impl Fn() -> std::io::Result<bool>,
    sleep: impl Fn(),
) -> bool {
    loop {
        // Snapshot processes outside the lock, then recheck ownership before switching.
        let active = game_on();
        let guard = lock(&PLAN);
        match mine() {
            Ok(false) => return false,
            Ok(true) => match model::restore_step(mode(), plan, active) {
                Step::Wait => {}
                Step::Restore if set(back) => return true,
                Step::Restore => {}
                Step::Stop => return true,
            },
            Err(_) => {}
        }
        drop(guard);
        sleep();
    }
}

/// The program's processes (and, for a program, anything under its folder, as launcher stubs
/// start the real game there).
fn running(t: &Title) -> Option<u32> {
    let under = |f: &str| format!("{}\\", f.trim_end_matches('\\').to_lowercase());
    let folders: Vec<String> = t
        .folder
        .iter()
        .cloned()
        .chain(t.program_folder())
        .map(|f| under(&f))
        .collect();
    let exe = t.location.to_lowercase();
    crate::sys::process_list()
        .into_iter()
        .find(|(_, p)| {
            let p = p.to_lowercase();
            p == exe || folders.iter().any(|f| p.starts_with(f))
        })
        .map(|p| p.0)
}
/// V1's watch: 5 s looks (none while a found process lives: it is waited on); gone after three misses; a launcher that never showed gives up at
/// 150 s. Returns the start (unix) and minutes played.
fn watch(t: &Title) -> Option<(u64, u32)> {
    watch_with(
        || running(t),
        crate::sys::wait_exit,
        || std::thread::sleep(Duration::from_secs(5)),
        Instant::now,
    )
}
fn watch_with(
    mut find: impl FnMut() -> Option<u32>,
    mut wait_exit: impl FnMut(u32),
    mut nap: impl FnMut(),
    now: impl Fn() -> Instant,
) -> Option<(u64, u32)> {
    let (start, mut first, mut seen, mut misses) = (now(), None, None, 0);
    loop {
        nap();
        if let Some(pid) = find() {
            first.get_or_insert((now(), crate::app::now()));
            wait_exit(pid);
            seen = Some(now());
            misses = 0;
        } else if first.is_none() {
            if now() - start > Duration::from_secs(150) {
                break;
            }
        } else {
            misses += 1;
            if misses >= 3 {
                break;
            }
        }
    }
    let ((at, unix), last) = (first?, seen?);
    Some((unix, ((last - at).as_secs_f32() / 60.).round() as u32))
}

/// Learn from play, for as long as the host runs (Glass, or the window's process): a program
/// seen fullscreen is remembered with how long it was in front, and offered once it has quit.
// shortcut: it also looks while "Offer to add games I play" is off (that is checked when an
// offer is saved); stop it there if the 5 s look ever shows in an idle measurement.
fn learn() {
    if SERVICE.learning.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        let mut full = glass_sys::desktop::Fullscreen::default();
        let mut seen: HashMap<String, (Instant, Instant)> = HashMap::new();
        loop {
            std::thread::sleep(Duration::from_secs(5));
            if full.active(&[]).unwrap_or(false)
                && let Some(exe) = crate::sys::foreground_program()
            {
                let now = Instant::now();
                seen.entry(exe).or_insert((now, now)).1 = now;
            }
            if seen.is_empty() {
                continue;
            }
            for (exe, secs) in quit(&mut seen, &crate::sys::processes()) {
                tell(Note::Offer(exe, secs));
            }
        }
    });
}
/// Programs in `seen` that no longer run, with their time in front; removed from `seen`.
pub fn quit(
    seen: &mut HashMap<String, (Instant, Instant)>,
    running: &[String],
) -> Vec<(String, u32)> {
    let gone: Vec<String> = seen
        .keys()
        .filter(|e| !running.iter().any(|r| r.eq_ignore_ascii_case(e)))
        .cloned()
        .collect();
    gone.into_iter()
        .filter_map(|e| {
            let (first, last) = seen.remove(&e)?;
            Some((e, (last - first).as_secs() as u32))
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    #[test]
    fn give_back_rules() {
        // A second game's launch keeps the owner's original mode as the way back.
        assert_eq!(way_back(Some(("steam:1".into(), 2, 0)), 0), 2);
        assert_eq!(way_back(None, 1), 1);
        let none = || {};
        // A refused switch is retried until it takes.
        let tries = Cell::new(0);
        let set = |m: u8| {
            assert_eq!(m, 2);
            tries.set(tries.get() + 1);
            tries.get() == 3
        };
        assert!(restore_loop(
            2,
            0,
            || Some(0),
            || false,
            set,
            || Ok(true),
            none
        ));
        assert_eq!(tries.get(), 3);
        // Waits while the game is in front, then gives back.
        let looks = Cell::new(0);
        let game_on = || {
            looks.set(looks.get() + 1);
            looks.get() < 1_200
        };
        assert!(restore_loop(
            2,
            0,
            || Some(0),
            game_on,
            |_| true,
            || Ok(true),
            none
        ));
        assert_eq!(looks.get(), 1_200);
        // The owner chose another mode after the game started: never switched away from it.
        assert!(restore_loop(
            2,
            0,
            || Some(1),
            || false,
            |_| panic!("switched"),
            || Ok(true),
            none
        ));
        // A newer launch took the row over: this loop leaves it (and the switch) alone.
        assert!(!restore_loop(
            2,
            0,
            || Some(0),
            || false,
            |_| panic!("switched"),
            || Ok(false),
            none
        ));
    }
    #[test]
    fn restart_waits_for_windowed_game_and_launcher_children() {
        let t = Title {
            folder: Some(r"C:\Games\Racer\".into()),
            ..Default::default()
        };
        let hint = watch_hint(&t).expect("known installation folder");
        assert_eq!(receipt_hint("steam:1"), None);
        assert_eq!(receipt_hint("1:2:3"), None);
        assert!(!watched_process(hint, r"C:\Games\Racer2\game.exe"));
        let exited = Cell::new(false);
        assert!(restore_loop(
            2,
            1,
            || Some(1),
            || !exited.get() && watched_process(hint, r"c:\games\racer\bin\game.exe"),
            |m| {
                assert!(exited.get());
                m == 2
            },
            || Ok(true),
            || assert!(!exited.replace(true)),
        ));
    }
    #[test]
    fn receipts_fail_closed_and_survive_duplicate_launches() -> std::io::Result<()> {
        let d = std::env::temp_dir().join(format!("glass-plan-test-{}", std::process::id()));
        std::fs::write(&d, b"blocked")?;
        assert!(start_plan(&d, Some(42), 1, || Some(0), |_| panic!("no receipt")).is_err());
        std::fs::remove_file(&d)?;
        model::Prefs::open(&d, None)?;
        let first = start_plan(&d, Some(42), 1, || Some(0), |_| true)?.expect("first");
        assert_eq!(receipt_hint(&first.0), Some(42));
        assert!(start_plan(&d, Some(42), 1, || Some(1), |_| panic!("duplicate"))?.is_none());
        assert!(start_plan(&d, Some(42), 2, || Some(1), |_| false)?.is_none());
        assert_eq!(pending(&d)?.as_ref(), Some(&first));
        let next = start_plan(&d, Some(42), 2, || Some(1), |_| true)?.expect("second");
        replace_owned(&d, &first, "")?;
        assert_eq!(pending(&d)?, Some(next));
        let locked = Cell::new(true);
        let waits = Cell::new(0);
        assert!(restore_loop(
            0,
            1,
            || Some(1),
            || false,
            |_| true,
            || if locked.replace(false) {
                Err(std::io::ErrorKind::WouldBlock.into())
            } else {
                Ok(true)
            },
            || waits.set(waits.get() + 1)
        ));
        assert_eq!(waits.get(), 1);
        std::fs::remove_dir_all(d)
    }
    #[test]
    fn an_offer_waits_in_the_settings_for_the_window() -> std::io::Result<()> {
        let mut p = model::Prefs::memory(&[]);
        let windows = r"C:\Windows";
        remember_offer(&mut p, r"D:\a\known.exe", 600, windows)?;
        remember_offer(&mut p, r"D:\a\short.exe", 60, windows)?;
        remember_offer(&mut p, r"D:\a\new, game.exe", 600, windows)?;
        remember_offer(&mut p, r"D:\a\new, game.exe", 900, windows)?;
        let unknown = |e: &str, _: u32| !e.ends_with("known.exe");
        assert_eq!(
            take_offer(&mut p, unknown)?,
            Some((r"D:\a\new, game.exe".into(), 900))
        );
        assert_eq!(
            take_offer(&mut p, unknown)?,
            None,
            "asked once, known dropped"
        );
        p.set("games_learn", "0")?;
        remember_offer(&mut p, r"D:\a\new.exe", 600, windows)?;
        assert_eq!(take_offer(&mut p, unknown)?, None, "switched off");
        Ok(())
    }
    #[test]
    fn a_running_game_is_waited_on_not_listed_every_five_seconds() {
        let clock = Cell::new(Instant::now());
        let looks = Cell::new(0);
        let played = watch_with(
            || {
                looks.set(looks.get() + 1);
                // Running for an hour: polling would look 720 times.
                (looks.get() == 1).then_some(7)
            },
            |pid| {
                assert_eq!(pid, 7);
                clock.set(clock.get() + Duration::from_secs(3600));
            },
            || clock.set(clock.get() + Duration::from_secs(5)),
            || clock.get(),
        );
        assert_eq!(looks.get(), 4, "one look, then three misses after the exit");
        assert_eq!(played.map(|p| p.1), Some(60));
    }
    #[test]
    fn offers_after_quit() {
        let t0 = Instant::now();
        let mut seen = HashMap::new();
        seen.insert(
            r"D:\x\game.exe".to_string(),
            (t0, t0 + Duration::from_secs(400)),
        );
        seen.insert(r"D:\y\other.exe".to_string(), (t0, t0));
        // Still running (left fullscreen only): not offered yet.
        assert!(
            quit(
                &mut seen,
                &[r"d:\X\GAME.exe".into(), r"D:\y\other.exe".into()]
            )
            .is_empty()
        );
        let got = quit(&mut seen, &[r"D:\y\other.exe".into()]);
        assert_eq!(got, [(r"D:\x\game.exe".to_string(), 400)]);
        assert_eq!(seen.len(), 1);
        let stub = Title {
            key: r"manual:d:\games\stub\launch.exe".into(),
            location: r"D:\Games\Stub\launch.exe".into(),
            ..Title::default()
        };
        assert_eq!(stub.program_folder().as_deref(), Some(r"D:\Games\Stub"));
        let steam = Title {
            key: "steam:1".into(),
            location: "steam://rungameid/1".into(),
            ..Title::default()
        };
        assert_eq!(steam.program_folder(), None);
    }
}
