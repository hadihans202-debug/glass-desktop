//! The Control Center's Glass slider (V1 `GlassWindow.Tint`, key `glass_tint` 0..1): 0 clear,
//! 50 as designed, 100 thickest. One value per process: the CC sets it while it is dragged and
//! every glass fill (`glass_core::glass_fill`) reads it on its next render.
//!
//! Also the glass level (settings `glass_level`, 0 liquid .. 100 frosted, with optional
//! `glass_level_<surface>` overrides): a UI thread names the surface it draws ([`draw_as`]) and
//! glass-ui / glass-core read that surface's level. Changes share the slider's [`generation`].
use std::{
    cell::Cell,
    sync::atomic::{AtomicU8, AtomicU32, Ordering},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Threading::GetCurrentProcessId,
        UI::WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetWindowThreadProcessId, PostMessageW, WM_NULL,
        },
    },
    core::BOOL,
};
/// Level in the low byte, a change count above it (so a loop can tell a change it missed).
static STATE: AtomicU32 = AtomicU32::new(50);
/// The level now (50 until [`load`] or [`set`]).
pub fn level() -> u8 {
    (STATE.load(Ordering::Acquire) & 0xff) as u8
}
/// Changes since start: a surface re-renders when this moved since its last frame.
pub fn generation() -> u32 {
    STATE.load(Ordering::Acquire) >> 8
}
/// `glass_tint` from the shared settings text (V1 stores 0..1; missing or bad: as designed).
pub fn parse(settings: &str) -> u8 {
    settings
        .lines()
        .filter_map(|l| l.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("glass_tint"))
        .and_then(|(_, v)| v.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite())
        .map_or(50, |v| (v.clamp(0., 1.) * 100.).round() as u8)
}
/// The saved slider and glass levels, read by each process that draws glass (the shell, the HUD,
/// Games). Call again when the settings file changed: surfaces that moved are woken.
pub fn load() {
    let text = crate::settings_text();
    if store(parse(&text)) {
        wake();
    }
    load_levels(&text);
}
/// Only the glass levels from `settings` (a shell poll of the file; it leaves the slider alone,
/// which the Control Center sets live before its save lands). Wakes surfaces when one moved.
pub fn load_levels(settings: &str) {
    let next = lens_setting(settings);
    let mut moved = LENS.swap(next, Ordering::AcqRel) != next;
    for (slot, level) in LEVELS.iter().zip(levels(settings)) {
        moved |= slot.swap(level, Ordering::AcqRel) != level;
    }
    if moved {
        STATE.fetch_add(1 << 8, Ordering::AcqRel);
        wake();
    }
}
// One atomic snapshot prevents combining stale consent with a newly enabled lens.
const SAMPLE: u8 = 0x80;
fn lens_bits(depth: u8, consent: bool) -> u8 {
    depth.min(100) | if consent && depth > 0 { SAMPLE } else { 0 }
}
static LENS: AtomicU8 = AtomicU8::new(0);
pub fn lens_strength() -> u8 {
    LENS.load(Ordering::Acquire) & !SAMPLE
}
/// Saved opt-in only. The sampler must also guard games and sharing at capture time.
pub fn lens_sample() -> bool {
    LENS.load(Ordering::Acquire) & SAMPLE != 0
}
/// Background worker only. An unsaved preview or a stale process cache is
/// never permission to sample the desktop. A missing setting fails closed.
pub fn saved_lens_consent(settings: &str) -> bool {
    lens_setting(settings) & SAMPLE != 0
}
fn lens_setting(text: &str) -> u8 {
    let mut enabled = false;
    let mut strength = 75;
    let mut sample = false;
    for (k, v) in text.lines().filter_map(|line| line.split_once('=')) {
        match k.trim() {
            "glass_lens_big" => enabled = matches!(v.trim(), "1" | "true" | "on"),
            "glass_lens_sample" => sample = matches!(v.trim(), "1" | "true" | "on"),
            "glass_lens_strength" => {
                strength = v.trim().parse::<u32>().unwrap_or(75).clamp(1, 100) as u8
            }
            _ => {}
        }
    }
    lens_bits(if enabled { strength } else { 0 }, sample)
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
fn lens_sample_requires_explicit_opt_in_and_active_lens() {
    assert_eq!(lens_setting("glass_lens_sample=1"), 0);
    assert_eq!(lens_setting("glass_lens_big=1\nglass_lens_strength=22"), 22);
    assert_eq!(
        lens_setting("glass_lens_big=1\nglass_lens_sample=invalid"),
        75
    );
    assert_eq!(
        lens_setting("glass_lens_big=1\nglass_lens_sample=1\nglass_lens_strength=33"),
        33 | SAMPLE
    );
    assert_eq!(
        lens_setting("glass_lens_big=on\nglass_lens_sample=on\nglass_lens_sample=0"),
        75
    );
    assert_eq!(lens_bits(0, true), 0);
}
#[test]
fn lens_switch_preserves_independent_depth() {
    assert_eq!(lens_setting(""), 0);
    assert_eq!(
        lens_setting("glass_lens_big=off\nglass_lens_strength=99"),
        0
    );
    assert_eq!(lens_setting("glass_lens_big=1\nglass_lens_strength=34"), 34);
    assert_eq!(
        lens_setting("glass_lens_big=1\nglass_lens_strength=987"),
        100
    );
    assert_eq!(
        lens_setting("glass_lens_big=1\nglass_lens_strength=nan"),
        75
    );
}
/// A glass surface with its own optional level (`glass_level_<name>`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Surface {
    Dock = 1,
    Apps,
    Games,
    Bar,
    Menus,
}
const NAMES: [&str; 6] = ["", "_dock", "_apps", "_games", "_bar", "_menus"];
/// No override: the surface follows the global level.
const FOLLOW: u8 = 255;
/// `[global, dock, apps, games, bar, menus]`; the default is the owner's pick, liquid (0).
static LEVELS: [AtomicU8; 6] = [
    AtomicU8::new(0),
    AtomicU8::new(FOLLOW),
    AtomicU8::new(FOLLOW),
    AtomicU8::new(FOLLOW),
    AtomicU8::new(FOLLOW),
    AtomicU8::new(FOLLOW),
];
/// The levels in `settings`: `glass_level` (else the old `glass_material`: frosted 100, liquid 0)
/// and each `glass_level_<surface>` (missing or bad: follow the global level).
pub fn levels(settings: &str) -> [u8; 6] {
    let get = |key: &str| {
        settings
            .lines()
            .filter_map(|l| l.split_once('='))
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim())
    };
    let level = |key: &str| {
        get(key)
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0., 100.).round() as u8)
    };
    let global = level("glass_level").unwrap_or(match get("glass_material") {
        Some(m) if m.eq_ignore_ascii_case("frosted") => 100,
        _ => 0,
    });
    std::array::from_fn(|i| match i {
        0 => global,
        _ => level(&format!("glass_level{}", NAMES[i])).unwrap_or(FOLLOW),
    })
}
/// `surface`'s level now: its override, else the global one.
pub fn glass_level(surface: Surface) -> u8 {
    match LEVELS[surface as usize].load(Ordering::Acquire) {
        FOLLOW => LEVELS[0].load(Ordering::Acquire),
        level => level,
    }
}
/// A Settings or Control Center slider moved: `None` surface is the global level, `None` level
/// clears an override. Surfaces of this process redraw on their next frame (as [`set`]).
pub fn set_glass_level(surface: Option<Surface>, level: Option<u8>) {
    let slot = surface.map_or(0, |s| s as usize);
    let level = level.map_or(if slot == 0 { 0 } else { FOLLOW }, |l| l.min(100));
    if LEVELS[slot].swap(level, Ordering::AcqRel) != level {
        STATE.fetch_add(1 << 8, Ordering::AcqRel);
        wake();
    }
}
thread_local! {static DRAWS: Cell<Option<Surface>> = const { Cell::new(None) };}
/// This UI thread draws `surface` from now on (`None`: the old glass_material look). Returns the
/// previous one, so a menu built on another surface's thread can switch and switch back.
pub fn draw_as(surface: Option<Surface>) -> Option<Surface> {
    DRAWS.replace(surface)
}
/// The level of the surface this thread draws, if it named one.
pub fn thread_level() -> Option<u8> {
    DRAWS.get().map(glass_level)
}
/// The surface this thread draws, if it named one.
pub fn drawing() -> Option<Surface> {
    DRAWS.get()
}
fn store(level: u8) -> bool {
    let level = u32::from(level.min(100));
    STATE
        .try_update(Ordering::AcqRel, Ordering::Acquire, |s| {
            (s & 0xff != level).then(|| ((s >> 8).wrapping_add(1) << 8) | level)
        })
        .is_ok()
}
/// The slider moved: every glass surface of this process takes it on its next frame. Their
/// waiting loops are woken (WM_NULL to this process's `GlassV2.Host` windows) to draw it now.
pub fn set(level: u8) {
    if store(level) {
        wake();
    }
}
fn wake() {
    unsafe extern "system" fn each(hwnd: HWND, me: LPARAM) -> BOOL {
        let mut pid = 0;
        let mut class = [0u16; 16];
        // SAFETY: a window handle Windows passed in; local out-buffers.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let n = if pid == me.0 as u32 {
                GetClassNameW(hwnd, &mut class) as usize
            } else {
                0
            };
            if class[..n] == *windows::core::w!("GlassV2.Host").as_wide() && n > 0 {
                let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    // SAFETY: a plain callback with a pid by value; no state outlives the call.
    unsafe {
        let _ = EnumWindows(Some(each), LPARAM(GetCurrentProcessId() as isize));
    }
}
#[test]
fn reads_v1_values_and_counts_changes() {
    assert_eq!(parse("a=1\r\nglass_tint=0\r\n"), 0);
    assert_eq!(parse("GLASS_TINT = 0.35"), 35);
    assert_eq!(parse("glass_tint=7"), 100);
    assert_eq!(parse("glass_tint=nan"), 50);
    assert_eq!(parse(""), 50);
    let g = generation();
    assert!(store(20) && level() == 20);
    assert!(!store(20), "same level: no change");
    assert_eq!(generation(), g + 1);
    store(50);
    // Glass levels (same test: they share the generation counter).
    assert_eq!(levels(""), [0, 255, 255, 255, 255, 255]);
    assert_eq!(levels("glass_material=frosted")[0], 100);
    assert_eq!(levels("glass_material=liquid\nglass_level=35")[0], 35);
    assert_eq!(levels("glass_material=frosted\nglass_level=0")[0], 0);
    let l = levels(
        "glass_level=140\nglass_level_dock=20\nglass_level_apps=x\nGLASS_LEVEL_MENUS = 70.4",
    );
    assert_eq!(l, [100, 20, 255, 255, 255, 70]);
    let g = generation();
    set_glass_level(Some(Surface::Games), Some(60));
    set_glass_level(None, Some(10));
    assert_eq!(
        (glass_level(Surface::Games), glass_level(Surface::Dock)),
        (60, 10)
    );
    assert_eq!(thread_level(), None);
    draw_as(Some(Surface::Dock));
    assert_eq!((thread_level(), drawing()), (Some(10), Some(Surface::Dock)));
    set_glass_level(Some(Surface::Games), None);
    set_glass_level(None, None);
    assert_eq!(glass_level(Surface::Games), 0);
    assert_eq!(generation(), g + 4);
    draw_as(None);
}
