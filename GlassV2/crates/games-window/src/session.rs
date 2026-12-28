//! Game sessions live outside the window: launching, setting what a game brings along (its
//! profile), watching it, recording its play time, giving everything back and noticing unlisted
//! games (learn from play). Each runs on its own thread and writes V2's games settings itself
//! (`model::update`: fresh read, atomic write), so closing the window loses nothing. The window
//! only shows what is written here.
use crate::model::{self, Power, Profile, Receipt, Step, Title};
use glass_sys::{nvidia::Fault, picker_link};
use std::{
    cell::RefCell,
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
    /// The game was started; what of its profile could not be set.
    Started(Vec<&'static str>),
    /// The GPU mode from before a game (0 Eco) did not come back, and is no longer tried.
    GpuKept(u8),
    /// A fullscreen program that isn't listed was played for `seconds`, and has now quit.
    Offer(String, u32),
}
type Listener = Box<dyn Fn(Note) + Send>;
struct Service {
    watching: Mutex<BTreeSet<String>>,
    busy: AtomicUsize,
    learning: AtomicBool,
    listener: Mutex<Option<Listener>>,
    /// Programs seen fullscreen while a game started here is watched.
    front: Mutex<BTreeSet<String>>,
    /// The programs whose FPS cap is in use, in small letters.
    capped: Mutex<BTreeSet<String>>,
    /// The rate and lid light pairs of the games that run, by game; ModePicker has the last.
    links: Mutex<Vec<(String, [u32; 2])>>,
}
static SERVICE: Service = Service {
    front: Mutex::new(BTreeSet::new()),
    capped: Mutex::new(BTreeSet::new()),
    links: Mutex::new(Vec::new()),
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
/// Switches to the game's mode and GPU in one request, with the receipt written before. `more`:
/// the game sets something else too, so a receipt is owed even when both stay.
fn start_plan(
    dir: &std::path::Path,
    hint: Option<u64>,
    want: (Option<u8>, Option<u8>),
    more: bool,
    now: impl Fn() -> Option<Power>,
    set: impl FnOnce(u8, Option<u8>),
) -> std::io::Result<Option<Receipt>> {
    let _guard = lock(&PLAN);
    let Some((current, gpu)) = now() else {
        return Ok(None);
    };
    let plan = want.0.unwrap_or(current);
    let moves = plan != current || want.1.is_some_and(|g| gpu != Some(g));
    if !moves && !more {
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
    let (previous, receipt) = model::update(dir, |p| {
        let previous = p.get("games_restore").to_owned();
        let (back, gpu_back) = way_back(model::parse_restore(&previous), (current, gpu));
        let receipt = Receipt {
            id,
            back,
            plan,
            // The mode alone moves: which GPU comes with it is ModePicker's to say, later.
            gpu: (gpu_back.filter(|g| *g <= 1))
                .map(|b| (b, want.1.or(gpu.filter(|_| plan == current)))),
        };
        p.set("games_restore", &model::restore_text(&receipt))?;
        Ok((previous, receipt))
    })?;
    let saved = pending(dir);
    if !saved.as_ref().is_ok_and(|r| r.as_ref() == Some(&receipt)) {
        replace_owned(dir, &receipt, &previous)?;
        return saved.map(|_| None);
    }
    if !moves {
        return Ok(Some(receipt));
    }
    set(plan, want.1);
    // Owed is what really changed: ModePicker may leave the GPU or refuse all of it.
    let (mode, now) = now().unwrap_or((current, gpu));
    if (mode, now) == (current, gpu) && !more {
        replace_owned(dir, &receipt, &previous)?;
        return Ok(None);
    }
    let real = Receipt {
        plan: mode,
        gpu: (receipt.gpu).map(|(back, set)| (back, set.and(now).or(set))),
        ..receipt.clone()
    };
    replace_owned(dir, &receipt, &model::restore_text(&real))?;
    Ok(Some(real))
}
fn replace_owned(dir: &std::path::Path, receipt: &Receipt, text: &str) -> std::io::Result<()> {
    model::update(dir, |p| {
        if model::parse_restore(p.get("games_restore")).as_ref() == Some(receipt) {
            p.set("games_restore", text)?;
        }
        Ok(())
    })
}

/// The mode and GPU to give back. A launch while another game's profile is still on keeps the
/// owner's original ones, not the first game's.
fn way_back(pending: Option<Receipt>, current: Power) -> Power {
    pending.map_or(current, |r| (r.back, r.gpu.map(|g| g.0)))
}

/// Caps this program's frame rate, with the cap from before written down first.
fn cap_on(
    dir: &std::path::Path,
    exe: &str,
    fps: u32,
    get: impl Fn(&str) -> Result<Option<u32>, Fault>,
    set: impl Fn(&str, Option<u32>) -> Result<(), Fault>,
) -> Result<(), Fault> {
    let now = get(exe)?;
    let kept = |_| Fault::Failed(0);
    let owed = model::update(dir, |p| {
        let owed = (p.caps_back().into_iter()).find(|c| c.exe.eq_ignore_ascii_case(exe));
        // One left over from a crash: the first way back stays, unless he set another since.
        let old = match &owed {
            Some(c) if now == Some(c.set) => c.old,
            _ => now,
        };
        if old != Some(fps) {
            p.owe_cap(exe, Some((old, fps)))?;
        }
        Ok(owed)
    })
    .map_err(kept)?;
    if now == Some(fps) {
        return Ok(());
    }
    let done = set(exe, Some(fps));
    if done.is_err() {
        // Nothing was changed: owed is what was owed before.
        let back = owed.map(|c| (c.old, c.set));
        model::update(dir, |p| p.owe_cap(exe, back)).map_err(kept)?;
    }
    done
}
/// Puts every cap back that no running game uses (`live`) and that is still ours. While the
/// driver cannot be asked (the RTX is off) it stays owed.
fn caps_off(
    dir: &std::path::Path,
    live: &BTreeSet<String>,
    get: impl Fn(&str) -> Result<Option<u32>, Fault>,
    set: impl Fn(&str, Option<u32>) -> Result<(), Fault>,
) -> std::io::Result<()> {
    for c in model::update(dir, |p| Ok(p.caps_back()))? {
        if live.contains(&c.exe.to_lowercase()) {
            continue;
        }
        let done = match get(&c.exe) {
            Ok(now) if now == Some(c.set) => set(&c.exe, c.old).is_ok(),
            Ok(_) | Err(Fault::Refused) => true,
            Err(_) => false,
        };
        if done {
            model::update(dir, |p| p.owe_cap(&c.exe, None))?;
        }
    }
    Ok(())
}
/// The game `key` came with these pairs (None: it is over): what ModePicker is to be told.
fn link(links: &mut Vec<(String, [u32; 2])>, key: &str, on: Option<[u32; 2]>) -> [u32; 2] {
    links.retain(|l| l.0 != key);
    links.extend(on.map(|pairs| (key.to_owned(), pairs)));
    links.last().map_or([0; 2], |l| l.1)
}
fn tell_picker(key: &str, on: Option<[u32; 2]>) -> bool {
    let mut links = lock(&SERVICE.links);
    let [ac, battery] = link(&mut links, key, on);
    picker_link::send(picker_link::GAME, ac as usize, battery as isize)
}
/// Sets what the game brings along, in this order: mode and GPU, rate and lid light, FPS cap
/// (the driver needs the RTX on). Returns what is to be given back and what did not work.
fn prepare(t: &Title, profile: &Profile) -> (Option<Receipt>, Vec<&'static str>) {
    let mut missed = vec![];
    let side = profile[usize::from(crate::sys::on_battery())];
    let pairs = profile.map(|s| picker_link::game_pair(s.hz, s.lid));
    let (linked, wants) = (pairs != [0; 2], (side.mode, side.gpu));
    let Some(d) = dir() else {
        return (None, missed);
    };
    let more = linked || side.cap.is_some();
    let was = crate::sys::power_now();
    let owed = start_plan(
        &d,
        watch_hint(t),
        wants,
        more,
        crate::sys::power_now,
        |m, g| {
            crate::sys::set_power(m, g);
        },
    )
    .ok()
    .flatten();
    if wants != (None, None) {
        let now = crate::sys::power_now();
        if wants.0.is_some_and(|m| now.is_none_or(|n| n.0 != m)) {
            missed.push("the power mode");
        }
        if wants.1.is_some_and(|g| now.is_none_or(|n| n.1 != Some(g))) {
            missed.push("the GPU");
        }
    }
    if linked && !tell_picker(&t.key, Some(pairs)) {
        missed.push("the refresh rate and lid light");
    }
    let exe = model::update(&d, |p| Ok(p.exe(t))).ok().flatten();
    if let (Some(fps), Some(exe)) = (side.cap, exe) {
        let coming = rtx_coming(was, crate::sys::power_now(), wants);
        match cap_when_ready(&d, &exe, fps, coming) {
            Ok(()) => {}
            // In Eco there is no cap; the sheet says so.
            Err(Fault::Unavailable) if eco() => {}
            Err(_) => missed.push("the FPS cap"),
        }
    }
    (owed, missed)
}
fn eco() -> bool {
    crate::sys::power_now().is_some_and(|n| n.1 == Some(0))
}
/// The GPU mode ModePicker pairs with a G-Helper mode: Balanced and Turbo with Standard, Silent
/// with Eco. None: one of his own, not known here.
fn paired(mode: u8) -> Option<u8> {
    match mode {
        0 | 1 => Some(1),
        2 => Some(0),
        _ => None,
    }
}
/// The RTX was off and this switch turns it on. `wants` is the profile's mode and GPU; a GPU
/// asked for by name was already waited for, so it shows in `now` or was refused.
fn rtx_coming(was: Option<Power>, now: Option<Power>, wants: (Option<u8>, Option<u8>)) -> bool {
    let Some((mode, Some(0))) = was else {
        return false;
    };
    match wants {
        (_, Some(_)) => now.is_some_and(|n| n.1 != Some(0)),
        (Some(m), None) => m != mode && paired(m) != Some(0),
        (None, None) => false,
    }
}
/// Asks the driver until it answers: every 500 ms, 20 times at most. In Eco once is enough,
/// or 3 s when the RTX should be `coming` on.
fn when_rtx_on(
    coming: bool,
    mut ask: impl FnMut() -> Result<(), Fault>,
    eco: impl Fn() -> bool,
    mut nap: impl FnMut(),
) -> Result<(), Fault> {
    let mut tries = 0;
    loop {
        let done = ask();
        tries += 1;
        if done != Err(Fault::Unavailable) || tries == 20 || (!coming || tries >= 6) && eco() {
            return done;
        }
        nap();
    }
}
/// The RTX takes a few seconds to come on after the switch.
fn cap_when_ready(dir: &std::path::Path, exe: &str, fps: u32, coming: bool) -> Result<(), Fault> {
    use glass_sys::nvidia::{cap, set_cap};
    let ask = || {
        let mut live = lock(&SERVICE.capped);
        let done = cap_on(dir, exe, fps, cap, set_cap);
        if done.is_ok() {
            live.insert(exe.to_lowercase());
        }
        done
    };
    let nap = || std::thread::sleep(Duration::from_millis(500));
    let done = when_rtx_on(coming, ask, eco, nap);
    // The sheet says it when only an administrator may.
    if done.is_ok() || done == Err(Fault::NeedsAdmin) {
        write(|p| p.set("games_cap_admin", if done.is_ok() { "" } else { "1" }));
    }
    done
}
/// The game `key` (its program `exe`) is over, or (both empty) none is on: its rate, lid light
/// and cap go. Before the GPU goes back: with the RTX off the driver cannot be asked.
fn settle(key: &str, exe: Option<String>) {
    tell_picker(key, None);
    let mut live = lock(&SERVICE.capped);
    if let Some(exe) = exe {
        live.remove(&exe.to_lowercase());
    }
    if let Some(d) = dir() {
        use glass_sys::nvidia::{cap, set_cap};
        // What cannot be put back now is tried again after the next game, or at the next start.
        let _ = caps_off(&d, &live, cap, set_cap);
    }
}

/// Start `t` with its launch options and profile. Live only: the window never calls this
/// in fixture mode. Returns at once; the session runs on its own thread.
pub fn play(t: Title, args: String, profile: Option<Profile>) {
    let now = crate::app::now();
    write(|p| p.mark_started(&t.key, now));
    tell(Note::Changed);
    // V1's watching set: a second launch of a game already watched adds no second session.
    let first = t.watchable() && lock(&SERVICE.watching).insert(t.key.clone());
    spawn(move || {
        let profile = profile.filter(|p| first && *p != Profile::default());
        let exe = || model::update(&dir()?, |p| Ok(p.exe(&t))).ok().flatten();
        // The one the cap is for: a better one may be learned while the game runs.
        let capped = profile.and_then(|_| exe());
        let (mut owed, missed) = (profile.as_ref()).map_or((None, vec![]), |p| prepare(&t, p));
        let (target, pass) = model::launch_target(&t, &args);
        let folder = t.program_folder();
        if crate::sys::launch(&target, pass.as_deref(), folder.as_deref()) {
            tell(Note::Started(missed));
            let settled = || {
                if let (Some(d), Some(r)) = (dir(), &mut owed) {
                    note_gpu(&d, r, crate::sys::power_now);
                }
            };
            if first && let Some((start, minutes, ran)) = watch(&t, settled) {
                write(|p| {
                    p.learn_exe(&t.key, &ran)?;
                    p.add_session(&t.key, start, minutes)
                });
                tell(Note::Changed);
            }
        } else {
            tell(Note::Failed);
        }
        if first {
            lock(&SERVICE.watching).remove(&t.key);
        }
        if profile.is_some() {
            settle(&t.key, capped);
        }
        if let Some(receipt) = owed {
            give_back(receipt);
        }
    });
}
/// Something still owed from before a restart: once its game is over, all of it goes back.
fn resume(receipt: Receipt) {
    let Some(d) = dir() else { return };
    while game_on(receipt_hint(&receipt.id)) {
        std::thread::sleep(Duration::from_secs(10));
    }
    // A newer launch took over: it gives everything back.
    if !matches!(pending(&d), Ok(r) if r.as_ref() != Some(&receipt)) {
        settle("", None);
    }
    give_back(receipt);
}
/// At Glass's start (not on window open): what is still owed from before a restart.
pub fn resume_pending() {
    learn();
    let Some(d) = dir() else { return };
    let _guard = lock(&PLAN);
    let serial = SERIAL.load(Ordering::Relaxed);
    match pending(&d) {
        Ok(Some(receipt)) => spawn(move || resume(receipt)),
        Ok(None) => spawn(|| settle("", None)),
        Err(_) => spawn(move || {
            for _ in 0..6 {
                std::thread::sleep(Duration::from_secs(5));
                let guard = lock(&PLAN);
                if serial != SERIAL.load(Ordering::Relaxed) {
                    break;
                }
                if let Ok(row) = pending(&d) {
                    drop(guard);
                    match row {
                        Some(receipt) => resume(receipt),
                        None => settle("", None),
                    }
                    break;
                }
            }
        }),
    }
}
fn game_on(hint: Option<u64>) -> bool {
    glass_sys::desktop::Fullscreen::default()
        .active(&[])
        .unwrap_or(true)
        || hint.is_some_and(|h| {
            // An empty Windows process snapshot means the query failed.
            let paths = crate::sys::processes();
            paths.is_empty() || paths.iter().any(|p| watched_process(h, p))
        })
}
/// The game's mode alone was set: writes down which GPU came with it, a few seconds later. From
/// then on another GPU mode is one he chose himself.
fn note_gpu(dir: &std::path::Path, r: &mut Receipt, now: impl Fn() -> Option<Power>) {
    let Some((back, None)) = r.gpu else { return };
    let Some((mode, Some(gpu @ 0..=1))) = now() else {
        return;
    };
    // Another mode is his; a GPU that is not the mode's own may still be on its way.
    if mode != r.plan || paired(mode).is_some_and(|p| p != gpu) {
        return;
    }
    let real = Receipt {
        gpu: Some((back, Some(gpu))),
        ..r.clone()
    };
    let _guard = lock(&PLAN);
    if replace_owned(dir, r, &model::restore_text(&real)).is_ok() {
        *r = real;
    }
}
fn give_back(mut receipt: Receipt) {
    let Some(d) = dir() else { return };
    let hint = receipt_hint(&receipt.id);
    let end = restore_loop(
        &mut receipt,
        crate::sys::power_now,
        || game_on(hint),
        crate::sys::give_power,
        |r| pending(&d).map(|p| p.as_ref() == Some(r)),
        |old, new| replace_owned(&d, old, &model::restore_text(new)),
        || std::thread::sleep(Duration::from_secs(10)),
    );
    if end != End::Lost {
        let _guard = lock(&PLAN);
        let _ = replace_owned(&d, &receipt, "");
    }
    tell(Note::Changed);
    if let End::GpuKept(gpu) = end {
        tell(Note::GpuKept(gpu));
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    /// A newer launch gives everything back.
    Lost,
    Done,
    /// All but this GPU mode, asked for `GPU_ASKS` times.
    GpuKept(u8),
}
/// Every 10 s for 5 minutes: a game's launcher may hold the RTX a while after it.
const GPU_ASKS: u32 = 30;
/// Serialize one ownership check and hardware action at a time, never the wait. A GPU that does
/// not come back at once stays owed (`save` writes the smaller receipt) and is asked for again.
fn restore_loop(
    receipt: &mut Receipt,
    now: impl Fn() -> Option<Power>,
    game_on: impl Fn() -> bool,
    set: impl Fn(u8, Option<u8>) -> bool,
    mine: impl Fn(&Receipt) -> std::io::Result<bool>,
    save: impl Fn(&Receipt, &Receipt) -> std::io::Result<()>,
    sleep: impl Fn(),
) -> End {
    let mut asked = 0;
    loop {
        // Snapshot processes outside the lock, then recheck ownership before switching.
        let active = game_on();
        let guard = lock(&PLAN);
        match mine(receipt) {
            Ok(false) => return End::Lost,
            Ok(true) => {
                let at = now();
                // The mode is back already: another one is his choice since, with its GPU.
                if asked > 0 && at.is_some_and(|n| n.0 != receipt.plan) {
                    return End::Done;
                }
                match model::restore_step(at, receipt, active) {
                    Step::Stop => return End::Done,
                    Step::Restore(_, Some(gpu)) if asked == GPU_ASKS => return End::GpuKept(gpu),
                    Step::Restore(mode, gpu) if set(mode, gpu) => {
                        let Some(back) = gpu else { return End::Done };
                        if now().is_some_and(|n| n.1 == gpu) {
                            return End::Done;
                        }
                        asked += 1;
                        let on = at.and_then(|n| n.1).filter(|g| *g <= 1);
                        let left = Receipt {
                            back: mode,
                            plan: mode,
                            gpu: Some((back, on)),
                            ..receipt.clone()
                        };
                        if left != *receipt && save(receipt, &left).is_ok() {
                            *receipt = left;
                        }
                    }
                    Step::Wait | Step::Restore(..) => {}
                }
            }
            Err(_) => {}
        }
        drop(guard);
        sleep();
    }
}

/// Is this program (its path) the game's? (For a program anything under its folder is, as
/// launcher stubs start the real game there.)
fn of_game(t: &Title) -> impl Fn(&str) -> bool + use<> {
    let under = |f: &str| format!("{}\\", f.trim_end_matches('\\').to_lowercase());
    let folders: Vec<String> = t
        .folder
        .iter()
        .cloned()
        .chain(t.program_folder())
        .map(|f| under(&f))
        .collect();
    let exe = t.location.to_lowercase();
    move |p| {
        let p = p.to_lowercase();
        p == exe || folders.iter().any(|f| p.starts_with(f))
    }
}
/// V1's watch: 5 s looks (none while a found process lives: it is waited on); gone after three misses; a launcher that never showed gives up at
/// 150 s. Returns the start (unix), minutes played and the game's program: the one seen
/// fullscreen, else the one that ran longest (not the launcher stub). `settled` runs once, 5 s in.
fn watch(t: &Title, settled: impl FnOnce()) -> Option<(u64, u32, String)> {
    let mine = of_game(t);
    let mut settled = Some(settled);
    let (found, longest) = (RefCell::new(String::new()), RefCell::default());
    let (start, minutes) = watch_with(
        || {
            let (pid, path) = (crate::sys::process_list().into_iter()).find(|(_, p)| mine(p))?;
            found.replace(path);
            Some(pid)
        },
        |pid| {
            let at = Instant::now();
            crate::sys::wait_exit(pid);
            longer(&mut longest.borrow_mut(), at.elapsed(), &found.borrow());
        },
        || {
            std::thread::sleep(Duration::from_secs(5));
            if let Some(settled) = settled.take() {
                settled();
            }
        },
        Instant::now,
    )?;
    let mut front = lock(&SERVICE.front);
    let seen = front.iter().find(|p| mine(p)).cloned();
    front.retain(|p| !mine(p));
    Some((start, minutes, seen.unwrap_or(longest.into_inner().1)))
}
fn longer(longest: &mut (Duration, String), ran: Duration, path: &str) {
    if ran >= longest.0 {
        *longest = (ran, path.to_owned());
    }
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
        let mut wait = learn_wait(false);
        loop {
            std::thread::sleep(wait);
            let covered = full.active(&[]).unwrap_or(false);
            wait = learn_wait(covered);
            if covered && let Some(exe) = crate::sys::foreground_program() {
                let now = Instant::now();
                if !lock(&SERVICE.watching).is_empty() {
                    lock(&SERVICE.front).insert(exe.clone());
                }
                seen.entry(exe).or_insert((now, now)).1 = now;
            }
            for (exe, secs) in over(&mut seen, covered, crate::sys::processes) {
                tell(Note::Offer(exe, secs));
            }
        }
    });
}
/// The learner's next look: rare while something is full screen, so a game is left alone.
/// (Its time in front is then right to about 15 s.)
fn learn_wait(covered: bool) -> Duration {
    Duration::from_secs(if covered { 15 } else { 5 })
}
/// [`quit`], but the programs are only listed when one could be over: nothing was seen, or
/// something is full screen, and the list is not asked for.
fn over(
    seen: &mut HashMap<String, (Instant, Instant)>,
    covered: bool,
    processes: impl FnOnce() -> Vec<String>,
) -> Vec<(String, u32)> {
    if covered || seen.is_empty() {
        return vec![];
    }
    quit(seen, &processes())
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
    /// While something is full screen the learner looks rarely and never lists the programs.
    #[test]
    fn the_learner_leaves_a_game_alone() {
        let secs = |covered| learn_wait(covered).as_secs();
        assert_eq!((secs(false), secs(true)), (5, 15));
        let at = Instant::now();
        let game = (r"C:\Fixture\game.exe".to_owned(), (at, at));
        let mut seen = HashMap::from([game]);
        let listed = || -> Vec<String> { panic!("the programs were listed") };
        assert!(over(&mut seen, true, listed).is_empty());
        assert!(over(&mut HashMap::new(), false, listed).is_empty());
        assert_eq!(seen.len(), 1, "still watched");
        assert_eq!(over(&mut seen, false, Vec::new).len(), 1, "it has quit");
        assert!(seen.is_empty());
    }
    fn receipt(back: u8, plan: u8) -> Receipt {
        Receipt {
            id: "1:2:3".into(),
            back,
            plan,
            gpu: None,
        }
    }
    /// [`restore_loop`] with a receipt nobody rewrites; true once all of it is back.
    fn gives_back(
        receipt: &Receipt,
        now: impl Fn() -> Option<Power>,
        game_on: impl Fn() -> bool,
        set: impl Fn(u8, Option<u8>) -> bool,
        mine: impl Fn() -> std::io::Result<bool>,
        sleep: impl Fn(),
    ) -> bool {
        let (mine, save) = (|_: &_| mine(), |_: &_, _: &_| panic!("no GPU is owed"));
        restore_loop(&mut receipt.clone(), now, game_on, set, mine, save, sleep) == End::Done
    }
    /// A launcher holds the RTX after the game: Eco is asked for again, and not for ever.
    #[test]
    fn eco_is_asked_for_until_it_comes_back() {
        // He was in Silent and Eco; the game had Turbo and the RTX. `free`: the ask that works.
        // `picks`: after that many asks he picks Balanced himself.
        let run = |free: u32, picks: u32| {
            let (at, asks) = (Cell::new((1, Some(1))), Cell::new(0));
            let mut owed = Receipt {
                gpu: Some((0, Some(1))),
                ..receipt(2, 1)
            };
            let disk = RefCell::new(owed.clone());
            let end = restore_loop(
                &mut owed,
                || Some(at.get()),
                || false,
                |mode, gpu| {
                    assert_eq!((mode, gpu), (2, Some(0)));
                    asks.set(asks.get() + 1);
                    let gpu = if asks.get() == free { 0 } else { 1 };
                    at.set((mode, Some(gpu)));
                    true
                },
                |r| Ok(*disk.borrow() == *r),
                |old, new| {
                    assert_eq!(*disk.borrow(), *old);
                    let text = model::restore_text(new);
                    disk.replace(model::parse_restore(&text).expect("a row"));
                    Ok(())
                },
                || {
                    // Nothing is locked while it waits, or the next Play would wait too.
                    assert!(PLAN.try_lock().is_ok());
                    if asks.get() == picks {
                        at.set((0, Some(1)));
                    }
                },
            );
            assert_eq!(*disk.borrow(), owed);
            (end, asks.get(), at.get())
        };
        assert_eq!(run(1, 99), (End::Done, 1, (2, Some(0))));
        assert_eq!(run(4, 99), (End::Done, 4, (2, Some(0))));
        assert_eq!(run(99, 99), (End::GpuKept(0), GPU_ASKS, (2, Some(1))));
        assert_eq!(run(99, 2), (End::Done, 2, (0, Some(1))), "his choice stays");
    }
    #[test]
    fn the_cap_waits_for_the_rtx_only_when_it_comes_on() {
        let on = |mode, gpu| Some((mode, Some(gpu)));
        // Eco stays or comes, by name or with Silent.
        assert!(!rtx_coming(on(0, 1), on(2, 0), (Some(2), Some(0))));
        assert!(!rtx_coming(on(0, 1), on(2, 1), (Some(2), None)));
        assert!(!rtx_coming(on(2, 0), on(2, 0), (Some(2), None)));
        assert!(!rtx_coming(on(2, 0), on(2, 0), (None, Some(1))), "refused");
        assert!(rtx_coming(on(2, 0), on(2, 1), (None, Some(1))));
        assert!(rtx_coming(on(2, 0), on(1, 0), (Some(1), None)));
        // How often the driver is asked: `ready` is the ask it answers.
        let asks = |coming, eco: bool, ready| {
            let mut n = 0;
            let ask = || {
                n += 1;
                if n == ready {
                    Ok(())
                } else {
                    Err(Fault::Unavailable)
                }
            };
            let done = when_rtx_on(coming, ask, || eco, || {});
            (done.is_ok(), n)
        };
        assert_eq!(
            asks(false, true, 99),
            (false, 1),
            "Eco: the game starts now"
        );
        assert_eq!(asks(true, true, 99), (false, 6), "it never left Eco");
        assert_eq!(asks(true, false, 9), (true, 9));
        assert_eq!(asks(true, false, 99), (false, 20));
    }
    #[test]
    fn the_gpu_that_came_with_the_mode_is_written_down() -> std::io::Result<()> {
        let d = std::env::temp_dir().join(format!("glass-gpu-test-{}", std::process::id()));
        model::Prefs::open(&d, None)?;
        let start = Receipt {
            gpu: Some((1, None)),
            ..receipt(0, 1)
        };
        let text = model::restore_text(&start);
        model::update(&d, |p| p.set("games_restore", &text))?;
        let mut r = start.clone();
        // Still on its way, or another mode: nothing is known yet.
        note_gpu(&d, &mut r, || Some((1, Some(0))));
        note_gpu(&d, &mut r, || Some((0, Some(1))));
        assert_eq!(r, start);
        note_gpu(&d, &mut r, || Some((1, Some(1))));
        assert_eq!(r.gpu, Some((1, Some(1))));
        assert_eq!(pending(&d)?.as_ref(), Some(&r));
        // He goes to Eco while he plays: his mode comes back, and Eco stays.
        let end = model::restore_step(Some((1, Some(0))), &r, false);
        assert_eq!(end, Step::Restore(0, Some(0)));
        std::fs::remove_dir_all(d)
    }
    #[test]
    fn give_back_rules() {
        // A second game's launch keeps the owner's original mode and GPU as the way back.
        let gpu = Some((0, Some(1)));
        let first = Receipt {
            gpu,
            ..receipt(2, 0)
        };
        assert_eq!(way_back(Some(first), (0, Some(1))), (2, Some(0)));
        assert_eq!(way_back(None, (1, Some(1))), (1, Some(1)));
        let none = || {};
        let game = receipt(2, 0);
        let on = |mode| move || Some((mode, None));
        // A refused switch is retried until it takes.
        let tries = Cell::new(0);
        let set = |m: u8, _| {
            assert_eq!(m, 2);
            tries.set(tries.get() + 1);
            tries.get() == 3
        };
        assert!(gives_back(&game, on(0), || false, set, || Ok(true), none));
        assert_eq!(tries.get(), 3);
        // Waits while the game is in front, then gives back.
        let looks = Cell::new(0);
        let game_on = || {
            looks.set(looks.get() + 1);
            looks.get() < 1_200
        };
        assert!(gives_back(
            &game,
            on(0),
            game_on,
            |_, _| true,
            || Ok(true),
            none
        ));
        assert_eq!(looks.get(), 1_200);
        // The owner chose another mode after the game started: never switched away from it.
        assert!(gives_back(
            &game,
            on(1),
            || false,
            |_, _| panic!("switched"),
            || Ok(true),
            none
        ));
        // A newer launch took the row over: this loop leaves it (and the switch) alone.
        assert!(!gives_back(
            &game,
            on(0),
            || false,
            |_, _| panic!("switched"),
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
        assert!(gives_back(
            &receipt(2, 1),
            || Some((1, None)),
            || !exited.get() && watched_process(hint, r"c:\games\racer\bin\game.exe"),
            |m, _| {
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
        let at = Cell::new((0, Some(0)));
        let now = || Some(at.get());
        let mode = |m| (Some(m), None);
        // ModePicker pairs the GPU: Silent (2) with Eco, the others with Standard.
        let takes = |m: u8, g: Option<u8>| at.set((m, g.or(Some((m != 2).into()))));
        let no = |_, _| panic!("switched");
        assert!(start_plan(&d, Some(42), mode(1), false, now, no).is_err());
        std::fs::remove_file(&d)?;
        model::Prefs::open(&d, None)?;
        let first = start_plan(&d, Some(42), mode(1), false, now, takes)?.expect("first");
        assert_eq!(receipt_hint(&first.id), Some(42));
        assert_eq!((first.back, first.plan, first.gpu), (0, 1, Some((0, None))));
        assert!(start_plan(&d, Some(42), mode(1), false, now, no)?.is_none());
        assert!(start_plan(&d, Some(42), mode(2), false, now, |_, _| {})?.is_none());
        assert_eq!(pending(&d)?.as_ref(), Some(&first));
        let next = start_plan(&d, Some(42), mode(2), false, now, takes)?.expect("second");
        assert_eq!(
            (next.back, next.gpu),
            (0, Some((0, None))),
            "his, not the first's"
        );
        replace_owned(&d, &first, "")?;
        assert_eq!(pending(&d)?, Some(next.clone()));
        replace_owned(&d, &next, "")?;
        // Only the GPU changes: owed too, and sent with the mode that is on.
        let gpu = (None, Some(1));
        let sent = |m: u8, g: Option<u8>| {
            assert_eq!((m, g), (2, Some(1)));
            takes(m, g);
        };
        let r = start_plan(&d, None, gpu, false, now, sent)?.expect("GPU only");
        assert_eq!((r.back, r.plan, r.gpu), (2, 2, Some((0, Some(1)))));
        replace_owned(&d, &r, "")?;
        // Only a cap or a rate: owed, nothing is switched.
        let r = start_plan(&d, None, (None, None), true, now, no)?.expect("cap only");
        assert_eq!((r.back, r.plan, r.gpu), (2, 2, Some((1, Some(1)))));
        replace_owned(&d, &r, "")?;
        // Refused, with a cap beside it: only what is true is owed.
        let r = start_plan(&d, None, (Some(1), Some(0)), true, now, |_, _| {})?.expect("cap");
        assert_eq!((r.back, r.plan, r.gpu), (2, 2, Some((1, Some(1)))));
        let locked = Cell::new(true);
        let waits = Cell::new(0);
        assert!(gives_back(
            &receipt(0, 1),
            || Some((1, None)),
            || false,
            |_, _| true,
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
    /// The driver's profiles, made up: program -> cap. `off`: the RTX is off.
    #[derive(Default)]
    struct Driver {
        caps: RefCell<HashMap<String, u32>>,
        off: Cell<bool>,
    }
    impl Driver {
        fn get(&self, exe: &str) -> Result<Option<u32>, Fault> {
            if self.off.get() {
                return Err(Fault::Unavailable);
            }
            Ok(self.caps.borrow().get(exe).copied())
        }
        fn set(&self, exe: &str, fps: Option<u32>) -> Result<(), Fault> {
            self.get(exe)?;
            match fps {
                Some(f) => self.caps.borrow_mut().insert(exe.into(), f),
                None => self.caps.borrow_mut().remove(exe),
            };
            Ok(())
        }
    }
    #[test]
    fn a_cap_is_owed_before_it_is_set_and_comes_back_once() -> std::io::Result<()> {
        let d = std::env::temp_dir().join(format!("glass-cap-test-{}", std::process::id()));
        model::Prefs::open(&d, None)?;
        let nv = Driver::default();
        let get = |e: &str| nv.get(e);
        let set = |e: &str, f: Option<u32>| nv.set(e, f);
        let owed = || model::update(&d, |p| Ok(p.caps_back()));
        let none = BTreeSet::new();
        // Written down before the driver is asked to change.
        let checked = |e: &str, f: Option<u32>| {
            assert_eq!(owed().expect("read").len(), 1);
            nv.set(e, f)
        };
        assert_eq!(cap_on(&d, "a.exe", 90, get, checked), Ok(()));
        // A crash, and the game again with another cap: the first way back stays.
        assert_eq!(cap_on(&d, "a.exe", 60, get, set), Ok(()));
        assert_eq!(owed()?[0].old, None);
        // In use: left alone. The RTX is off: tried again later.
        caps_off(&d, &BTreeSet::from(["a.exe".into()]), get, set)?;
        nv.off.set(true);
        caps_off(&d, &none, get, set)?;
        assert_eq!(cap_on(&d, "b.exe", 60, get, set), Err(Fault::Unavailable));
        assert_eq!(owed()?.len(), 1, "a cap never set is not owed");
        nv.off.set(false);
        caps_off(&d, &none, get, set)?;
        assert!(nv.caps.borrow().is_empty() && owed()?.is_empty());
        // One he set in NVIDIA's app comes back; one he changes meanwhile stays.
        nv.set("a.exe", Some(144)).expect("his");
        assert_eq!(cap_on(&d, "a.exe", 60, get, set), Ok(()));
        caps_off(&d, &none, get, set)?;
        assert_eq!(nv.get("a.exe"), Ok(Some(144)));
        assert_eq!(cap_on(&d, "a.exe", 60, get, set), Ok(()));
        nv.set("a.exe", Some(100)).expect("his");
        caps_off(&d, &none, get, set)?;
        assert_eq!((nv.get("a.exe"), owed()?.len()), (Ok(Some(100)), 0));
        // The same as his own: nothing to give back. Refused: nothing owed.
        assert_eq!(cap_on(&d, "a.exe", 100, get, set), Ok(()));
        let refuse = |_: &str, _| Err(Fault::NeedsAdmin);
        let refused = cap_on(&d, "a.exe", 60, get, refuse);
        assert_eq!((refused, owed()?.len()), (Err(Fault::NeedsAdmin), 0));
        std::fs::remove_dir_all(d)
    }
    #[test]
    fn modepicker_hears_the_game_that_still_runs() {
        let mut links = vec![];
        assert_eq!(link(&mut links, "a", Some([120, 60])), [120, 60]);
        assert_eq!(link(&mut links, "b", Some([60, 0])), [60, 0]);
        assert_eq!(link(&mut links, "b", None), [120, 60]);
        assert_eq!(
            link(&mut links, "", None),
            [120, 60],
            "a start clears nothing"
        );
        assert_eq!(link(&mut links, "a", None), [0, 0]);
    }
    #[test]
    fn the_program_that_ran_longest_is_the_game() {
        let mut longest = Default::default();
        for (secs, path) in [(4, "stub"), (900, "game"), (30, "reporter")] {
            longer(&mut longest, Duration::from_secs(secs), path);
        }
        assert_eq!(longest.1, "game");
        let t = Title {
            folder: Some(r"C:\Games\Racer\".into()),
            ..Default::default()
        };
        let mine = of_game(&t);
        assert!(mine(r"c:\games\RACER\bin\game.exe") && !mine(r"C:\Games\Racer2\game.exe"));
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
