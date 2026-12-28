//! The one "Liquid Glass" value (`glass_liquid`, 100 pure liquid glass, 0 frosted with a hint
//! of liquid), one per process: every surface on every thread reads it. A slider drag sets it
//! live ([`live`]) without touching the file; a loaded file applies it only when the file's
//! value changed ([`load_levels`], [`writing`]). Also the lens consent and the two appearance switches.
use std::{
    cell::Cell,
    sync::{
        OnceLock,
        atomic::{AtomicU8, AtomicU32, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Threading::GetCurrentProcessId,
        UI::WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetWindowThreadProcessId, PostMessageW,
            RegisterWindowMessageW, WM_NULL,
        },
    },
    core::BOOL,
};
/// A change count, so a loop can tell a change it missed.
static STATE: AtomicU32 = AtomicU32::new(0);
static LIQUID: AtomicU8 = AtomicU8::new(100);
/// The value the settings file last held (255: none seen yet).
static SAVED: AtomicU8 = AtomicU8::new(255);
/// The value this process last wrote to it (255: none since another one was read).
static WRITING: AtomicU8 = AtomicU8::new(255);
thread_local! {static FORCED_LIQUID: Cell<Option<u8>> = const { Cell::new(None) };}
/// The owner's choice for the app in front, for the menu bar and the Dock only.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum AppLook {
    #[default]
    Same,
    Clear,
    Solid,
    Hidden,
}
static APP: AtomicU8 = AtomicU8::new(AppLook::Same as u8);
/// The app in front changed its look: bar and Dock plates retune, and their threads wake.
pub fn set_app_look(look: AppLook) {
    if APP.swap(look as u8, Ordering::AcqRel) != look as u8 {
        changed();
    }
}
/// The glass value `surface` is drawn with: the app look for the bar and the Dock, else
/// [`liquid`], which the slider and the settings file keep seeing.
pub fn look_of(surface: Option<Surface>) -> u8 {
    let look = APP.load(Ordering::Acquire);
    match surface {
        Some(Surface::Bar | Surface::Dock) if look == AppLook::Clear as u8 => 100,
        Some(Surface::Bar | Surface::Dock) if look == AppLook::Solid as u8 => 0,
        _ => liquid(),
    }
}
/// The app look that steps `surface` past the slider: bar and Dock only, `Same` for all else.
pub fn app_step(surface: Option<Surface>) -> AppLook {
    let look = APP.load(Ordering::Acquire);
    match surface {
        Some(Surface::Bar | Surface::Dock) if look == AppLook::Clear as u8 => AppLook::Clear,
        Some(Surface::Bar | Surface::Dock) if look == AppLook::Solid as u8 => AppLook::Solid,
        Some(Surface::Bar | Surface::Dock) if look == AppLook::Hidden as u8 => AppLook::Hidden,
        _ => AppLook::Same,
    }
}
/// The bar and the Dock are asked out of the app's way.
pub fn app_hidden() -> bool {
    APP.load(Ordering::Acquire) == AppLook::Hidden as u8
}
/// The value now (100 until a file or a slider said otherwise).
pub fn liquid() -> u8 {
    FORCED_LIQUID
        .get()
        .unwrap_or_else(|| LIQUID.load(Ordering::Acquire))
}
/// Tests and proof pictures: this thread reads `g` instead of the process's value.
pub fn force_liquid(g: Option<u8>) {
    FORCED_LIQUID.set(g.map(|g| g.min(100)));
}
/// [`force_liquid`] holds on this thread.
pub fn liquid_forced() -> bool {
    FORCED_LIQUID.get().is_some()
}
/// Changes since start: a surface re-renders when this moved since its last frame.
pub fn generation() -> u32 {
    STATE.load(Ordering::Acquire)
}
fn changed() {
    STATE.fetch_add(1, Ordering::AcqRel);
    wake();
}
fn put(g: u8) -> bool {
    let g = g.min(100);
    LIQUID.swap(g, Ordering::AcqRel) != g
}
/// A slider moved: every glass surface of this process takes it on its next frame. Never
/// writes the file.
pub fn set_liquid(g: u8) {
    if put(g) {
        changed();
    }
}
/// This process is about to write `g` to the settings file: neither the old file nor the one
/// with `g` takes back a value a drag sets meanwhile.
pub fn writing(g: u8) {
    WRITING.store(g.min(100), Ordering::Release);
}
/// The window message that carries a dragged value to the other Glass processes.
pub fn message() -> u32 {
    static MESSAGE: OnceLock<u32> = OnceLock::new();
    // SAFETY: registers a constant name.
    *MESSAGE
        .get_or_init(|| unsafe { RegisterWindowMessageW(windows::core::w!("GlassV2.GlassLiquid")) })
}
/// A drag in one Glass process: this one and every other follow, the file is written by the
/// caller when the slider rests ([`writing`] first).
pub fn live(g: u8) {
    if put(g) {
        changed();
        post(message(), usize::from(liquid()), false);
    }
}
/// `glass_liquid`, else the old level turned round, else the old frosted material, else 100.
/// A pure read: the old keys are never written or removed (an older build still reads them).
pub fn liquid_of(settings: &str) -> u8 {
    let get = |key: &str| {
        settings
            .lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim())
    };
    let number = |key: &str| {
        get(key)
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0., 100.).round() as u8)
    };
    let frosted = || get("glass_material").is_some_and(|m| m.eq_ignore_ascii_case("frosted"));
    number("glass_liquid")
        .or_else(|| number("glass_level").map(|level| 100 - level))
        .unwrap_or_else(|| if frosted() { 0 } else { 100 })
}
/// The saved value and switches, read by each process that draws glass. Call again when the
/// settings file changed: surfaces that moved are woken.
pub fn load() {
    load_text(&crate::settings_text());
}
/// A missing file and a failed read (it is being replaced) both come back empty: what is
/// known stays, or one bad moment would clear the glass and end "Reduce transparency".
fn load_text(text: &str) {
    if !text.is_empty() {
        load_levels(text);
    }
}
/// [`load`] from `settings` text already read.
pub fn load_levels(settings: &str) {
    let next = lens_setting(settings);
    let mut moved = load_switches(settings);
    moved |= LENS.swap(next, Ordering::AcqRel) != next;
    let g = liquid_of(settings);
    if SAVED.swap(g, Ordering::AcqRel) != g && WRITING.load(Ordering::Acquire) != g {
        moved |= put(g);
        WRITING.store(255, Ordering::Release);
    }
    if moved {
        changed();
    }
}
// One atomic snapshot prevents combining stale consent with a newly enabled lens.
const SAMPLE: u8 = 0x80;
fn lens_bits(depth: u8, consent: bool) -> u8 {
    depth.min(100) | if consent && depth > 0 { SAMPLE } else { 0 }
}
static LENS: AtomicU8 = AtomicU8::new(0);
pub fn lens_strength() -> u8 {
    lens_now() & !SAMPLE
}
/// The sampler must also guard games, the camera and sharing at capture time.
pub fn lens_sample() -> bool {
    lens_now() & SAMPLE != 0
}
thread_local! {static FORCED_LENS: Cell<Option<u8>> = const { Cell::new(None) };}
/// Tests and proof pictures: this thread reads `(strength, sample)` instead of the
/// process's lens switches (`None`: the real ones). Other threads never see it.
pub fn force_lens(value: Option<(u8, bool)>) {
    FORCED_LENS.set(value.map(|(depth, sample)| lens_bits(depth, sample)));
}
fn lens_now() -> u8 {
    FORCED_LENS
        .get()
        .unwrap_or_else(|| LENS.load(Ordering::Acquire))
}
/// Background worker only. A missing settings file or "Reduce transparency" fails closed.
pub fn saved_lens_consent(settings: &str) -> bool {
    lens_setting(settings) & SAMPLE != 0
}
/// The lens follows the glass: on for any loaded settings unless "Reduce transparency".
fn lens_setting(text: &str) -> u8 {
    let solid = text
        .lines()
        .filter_map(|line| line.split_once('='))
        .any(|(k, v)| k.trim() == "solid_glass" && matches!(v.trim(), "1" | "true" | "on"));
    let on = !text.trim().is_empty() && !solid;
    lens_bits(if on { 100 } else { 0 }, on)
}
pub fn preview_lens(value: u8) {
    preview_lens_with_sample(value, false);
}
pub fn preview_lens_with_sample(depth: u8, consent: bool) {
    let value = lens_bits(depth, consent);
    if LENS.swap(value, Ordering::AcqRel) != value {
        STATE.fetch_add(1 << 8, Ordering::AcqRel);
        wake();
    }
}
#[test]
fn the_lens_is_on_for_any_saved_settings_unless_solid() {
    assert_eq!(lens_setting(""), 0, "a missing file fails closed");
    assert_eq!(lens_setting(" \r\n"), 0);
    assert_eq!(lens_setting("a=1"), 100 | SAMPLE);
    // The old switches are not honoured: the one slider has no consent switch.
    assert_eq!(
        lens_setting("glass_lens_big=0\nglass_lens_sample=0"),
        100 | SAMPLE
    );
    assert_eq!(lens_setting("solid_glass=1"), 0);
    assert!(saved_lens_consent("a=1") && !saved_lens_consent("solid_glass=on"));
    assert_eq!(lens_bits(0, true), 0);
}
#[test]
fn force_lens_is_per_thread() {
    let global = (lens_strength(), lens_sample());
    force_lens(Some((33, true)));
    assert_eq!((lens_strength(), lens_sample()), (33, true));
    let other = std::thread::spawn(|| (lens_strength(), lens_sample()));
    assert_eq!(other.join().expect("other thread"), global);
    force_lens(None);
    assert_eq!((lens_strength(), lens_sample()), global);
}
/// A glass surface a UI thread names. All surfaces read the one value: the name only picks
/// the lens and sampling policy.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Surface {
    Dock = 1,
    Apps,
    Games,
    Bar,
    Menus,
}
impl Surface {
    /// A big panel that keeps one still picture while open (ModePicker, Settings, Mission
    /// Control, Spotlight): the policy Apps and Games have. Every other surface is live glass.
    pub const PANEL: Self = Self::Apps;
}
thread_local! {static DRAWS: Cell<Option<Surface>> = const { Cell::new(None) };}
/// This UI thread draws `surface` from now on (`None`: the old glass_material look). Returns the
/// previous one, so a menu built on another surface's thread can switch and switch back.
pub fn draw_as(surface: Option<Surface>) -> Option<Surface> {
    DRAWS.replace(surface)
}
/// How frosted the glass is (0 liquid, 100 frosted): the one value, turned round.
pub fn thread_level() -> Option<u8> {
    Some(100 - look_of(drawing()))
}
/// The surface this thread draws, if it named one.
pub fn drawing() -> Option<Surface> {
    DRAWS.get()
}
/// "Reduce transparency" (`solid_glass`) and "Colourful icons" (`icon_color`,
/// `icon_color_dock_download`): one per process, all bits 0 is the default look.
static SWITCHES: AtomicU8 = AtomicU8::new(0);
pub const SOLID: u8 = 1;
pub const MONO: u8 = 2;
pub const NO_DOCK_DOWNLOAD: u8 = 4;
/// The moving wallpaper (`velvet_wallpaper`) is on.
pub const MOVING: u8 = 8;
/// "Glass in Energy Saver" turned off: solid panels there.
pub const NO_SAVER_GLASS: u8 = 16;
thread_local! {static FORCED: Cell<Option<u8>> = const { Cell::new(None) };}
/// Tests: this thread reads `bits` instead of the process's switches (`None`: the real ones).
pub fn force_switches(bits: Option<u8>) {
    FORCED.set(bits);
}
pub fn switches() -> u8 {
    FORCED
        .get()
        .unwrap_or_else(|| SWITCHES.load(Ordering::Acquire))
}
pub fn solid() -> bool {
    switches() & SOLID != 0
}
/// The desktop shows the moving wallpaper, not the picture Windows has.
pub fn moving_wallpaper() -> bool {
    switches() & MOVING != 0
}
/// One still picture of glass in Energy Saver (`saver_glass`, on unless turned off).
pub fn saver_glass() -> bool {
    switches() & NO_SAVER_GLASS == 0
}
pub fn colourful() -> bool {
    switches() & MONO == 0
}
/// The Dock's download ring: its own V1 key, under the colour switch.
pub fn dock_download() -> bool {
    switches() & (MONO | NO_DOCK_DOWNLOAD) == 0
}
/// The one icon rule: a decorative `accent`, or the surface's `ink` with "Colourful icons" off.
/// Warning (amber/red) and privacy marks do not go through it.
pub fn hue(accent: u32, ink: u32) -> u32 {
    if colourful() { accent } else { ink }
}
/// The same colour without its hue (alpha kept), for a tile or plate behind a glyph.
pub fn grey(argb: u32) -> u32 {
    let [b, g, r, _] = argb.to_le_bytes().map(u32::from);
    let y = (r * 2126 + g * 7152 + b * 722) / 10000;
    (argb & 0xff00_0000) | (y * 0x01_0101)
}
/// The switches from `settings`; true when one changed. Surfaces are not woken: use
/// [`load_levels`] unless the caller redraws itself (Settings).
pub fn load_switches(settings: &str) -> bool {
    let (mut solid, mut mono, mut quiet, mut moving) = (false, false, false, false);
    // Depth at rest shows the Windows picture itself: the glass keeps its cheap still copy.
    let (mut depth, mut plain) = (false, false);
    for (k, v) in settings.lines().filter_map(|line| line.split_once('=')) {
        let off = matches!(v.trim(), "0" | "false" | "off");
        let on = matches!(v.trim(), "1" | "true" | "on");
        match k.trim() {
            "solid_glass" => solid = on,
            "velvet_wallpaper" => moving = on,
            "icon_color" => mono = off,
            "icon_color_dock_download" => quiet = off,
            "wall_scene" => depth = v.trim().eq_ignore_ascii_case("depth"),
            "saver_glass" => plain = off,
            _ => {}
        }
    }
    let bits = u8::from(solid) * SOLID
        + u8::from(mono) * MONO
        + u8::from(quiet) * NO_DOCK_DOWNLOAD
        + u8::from(moving && !depth) * MOVING
        + u8::from(plain) * NO_SAVER_GLASS;
    SWITCHES.swap(bits, Ordering::AcqRel) != bits
}
/// Wake this process's waiting glass loops so they draw the change now.
fn wake() {
    post(WM_NULL, 0, true);
}
/// Which windows a post reaches: glass hosts, of this process (`own`) or of the others.
fn reaches(window: u32, me: u32, host: bool, own: bool) -> bool {
    host && (window == me) == own
}
fn post(msg: u32, value: usize, own: bool) {
    struct Post(u32, u32, usize, bool);
    unsafe extern "system" fn each(hwnd: HWND, what: LPARAM) -> BOOL {
        let mut pid = 0;
        let mut class = [0u16; 16];
        // SAFETY: a window handle Windows passed in, local out-buffers, and the caller's
        // `Post`, which outlives the enumeration.
        unsafe {
            let post = &*(what.0 as *const Post);
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let n = GetClassNameW(hwnd, &mut class) as usize;
            let host = n > 0 && class[..n] == *windows::core::w!("GlassV2.Host").as_wide();
            if reaches(pid, post.1, host, post.3) {
                let _ = PostMessageW(Some(hwnd), post.0, WPARAM(post.2), LPARAM(0));
            }
        }
        true.into()
    }
    // SAFETY: a plain callback reading one local value during the call.
    unsafe {
        let post = Post(msg, GetCurrentProcessId(), value, own);
        let _ = EnumWindows(Some(each), LPARAM(&raw const post as isize));
    }
}
#[test]
fn one_value_from_the_new_key_else_the_old_ones() {
    for (text, g) in [
        ("", 100),
        ("glass_liquid=40\nglass_level=0", 40),
        ("GLASS_LIQUID = 140", 100),
        ("glass_level=0", 100),
        ("glass_level=35\nglass_material=frosted", 65),
        ("glass_level=100", 0),
        ("glass_material=Frosted", 0),
        ("glass_material=liquid", 100),
        ("glass_liquid=nan\nglass_level=30", 70),
        // Never read: the per-surface levels, the tint and the lens switches.
        (
            "glass_level_dock=90\nglass_tint=0.15\nglass_lens_big=0",
            100,
        ),
    ] {
        assert_eq!(liquid_of(text), g, "{text}");
    }
}
#[test]
fn the_value_is_one_for_the_process_and_the_file_never_undoes_a_drag() {
    let g = generation();
    load_levels("glass_liquid=40");
    assert_eq!(liquid(), 40);
    assert!(generation() > g, "open surfaces hear of it");
    assert_eq!(
        thread_level(),
        Some(60),
        "a thread that names no surface too"
    );
    // A live drag, then the shell's 2 s pass over the unchanged file.
    set_liquid(70);
    let g = generation();
    load_levels("glass_liquid=40\nother=1");
    assert_eq!(liquid(), 70);
    set_liquid(70);
    assert_eq!(generation(), g, "nothing moved");
    // The writer is saving 70 while a new drag is at 80: neither the old file nor the new one
    // takes it back, and a later drag back to 40 and save lands.
    writing(70);
    set_liquid(80);
    load_levels("glass_liquid=40");
    assert_eq!(liquid(), 80);
    load_levels("glass_liquid=70");
    assert_eq!(liquid(), 80);
    // One failed read of the file is not a file without settings.
    load_text("");
    assert_eq!(liquid(), 80);
    assert!(lens_sample());
    load_levels("glass_liquid=40");
    assert_eq!(liquid(), 40);
    set_liquid(100);
    force_liquid(Some(5));
    assert_eq!((liquid(), thread_level()), (5, Some(95)));
    let other = std::thread::spawn(liquid);
    assert_eq!(other.join().expect("other thread"), 100);
    force_liquid(None);
    assert_eq!(thread_level(), Some(0));
    draw_as(Some(Surface::Dock));
    assert_eq!(drawing(), Some(Surface::Dock));
    // An app's look: bar and Dock only; the slider and the file keep the saved value.
    set_liquid(40);
    let g = generation();
    set_app_look(AppLook::Solid);
    assert!(generation() > g, "the Dock hears of it");
    assert_eq!((liquid(), thread_level()), (40, Some(100)));
    assert_eq!(look_of(Some(Surface::Menus)), 40);
    assert_eq!(look_of(None), 40);
    assert!(app_step(Some(Surface::Dock)) == AppLook::Solid);
    assert!(app_step(Some(Surface::Menus)) == AppLook::Same && app_step(None) == AppLook::Same);
    set_app_look(AppLook::Clear);
    assert_eq!(look_of(Some(Surface::Bar)), 100);
    assert!(app_step(Some(Surface::Bar)) == AppLook::Clear);
    set_app_look(AppLook::Hidden);
    assert!(app_hidden() && look_of(Some(Surface::Bar)) == 40);
    let g = generation();
    set_app_look(AppLook::Hidden);
    assert_eq!(generation(), g, "nothing moved");
    set_app_look(AppLook::Same);
    assert!(!app_hidden());
    set_liquid(100);
    draw_as(None);
    // The two switches (same test: a change counts on the same generation).
    assert!(!solid() && colourful() && dock_download() && hue(1, 2) == 1);
    let g = generation();
    load_levels("solid_glass=1\nicon_color=0");
    assert!(generation() > g, "open surfaces hear of it");
    assert!(solid() && !colourful() && !dock_download() && hue(1, 2) == 2);
    assert_eq!((lens_strength(), lens_sample()), (0, false));
    load_levels("icon_color_dock_download=off");
    assert!(!solid() && colourful() && !dock_download());
    assert_eq!((lens_strength(), lens_sample()), (100, true));
    load_levels("solid_glass=true\nicon_color=on");
    assert!(solid() && colourful() && dock_download());
    force_switches(Some(MONO));
    assert!(!solid() && !colourful(), "this thread's override");
    force_switches(None);
    let g = generation();
    load_switches("velvet_wallpaper=1\nwall_scene=depth");
    assert!(!moving_wallpaper(), "depth at rest is the Windows picture");
    load_switches("velvet_wallpaper=1\nwall_scene=sky\nsaver_glass=0");
    assert!(moving_wallpaper() && !saver_glass());
    load_switches("");
    assert!(saver_glass() && !moving_wallpaper(), "both default");
    load_levels("solid_glass=1\nicon_color=on\nvelvet_wallpaper=1");
    assert!(
        moving_wallpaper() && generation() > g,
        "rims let the still one go"
    );
    load_levels("");
    assert_eq!(switches(), 0);
    assert_eq!(grey(0x80ff0000), 0x80363636);
    assert_eq!(grey(0xffffffff), 0xffffffff);
}
#[test]
fn a_drag_reaches_the_glass_windows_of_other_processes_only() {
    assert!(reaches(7, 1, true, false), "another Glass process");
    assert!(
        !reaches(1, 1, true, false),
        "this one already has the value"
    );
    assert!(!reaches(7, 1, false, false), "not a glass window");
    assert!(
        reaches(1, 1, true, true) && !reaches(7, 1, true, true),
        "a wake is our own"
    );
}
