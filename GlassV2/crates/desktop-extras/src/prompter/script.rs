//! The script: a plain file on this PC, and the sheet he writes it in
//! (`GlassV2.exe --prompter-edit`). The words are never logged; the sheet and its text box are
//! left out of screen reads and shared screens, and where Windows refuses that, no word is put
//! in them.
use super::roll;
use crate::{BLUE, Look, MARGIN, Parts, Result, center, cover::work, fx, rect, text};
use glass_sys::search::keep_from_captures;
use glass_ui::{Event, Host, Input, Kind, Motion, Node, Paint, Preset, Role, TextBox, Ui};
use std::{
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Controls::{EM_GETMODIFY, EM_SETMODIFY, EM_SETSEL},
            Input::KeyboardAndMouse::{GetKeyState, VK_A, VK_CONTROL, VK_ESCAPE},
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::HSTRING,
};

const EM_REPLACESEL: u32 = 0x00C2;
const PAD: u32 = 16;
const RADIUS: f32 = 24.;
const W: u32 = 560;
const H: u32 = 420;
const ROW: u32 = 32;
/// The field, on the sheet.
const FIELD: [u32; 4] = [PAD, 52, W - 2 * PAD, H - 52 - 40 - ROW - PAD];
const FIELD_INK: u32 = 0xff1c293b;

const COUNT: usize = 10;
const PASTE: usize = 20;
const CLEAR: usize = 24;
const START: usize = 28;
const CLOSE: usize = 32;

/// `%LOCALAPPDATA%\GlassV2\teleprompter.txt`: the Control Center tile and the island look for
/// it there.
pub(super) fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"GlassV2\teleprompter.txt"))
}
/// None: no script. A file that can not be read as text is an error and is left alone.
pub(super) fn load(file: &Path) -> io::Result<Option<String>> {
    match std::fs::read(file) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(|s| Some(s.trim_start_matches('\u{feff}').to_string()))
            .map_err(|_| io::ErrorKind::InvalidData.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}
/// Written beside and renamed over, so it is never half there. Nothing but blanks deletes it.
pub(super) fn save(file: &Path, script: &str) -> io::Result<()> {
    if script.trim().is_empty() {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = file.with_extension("tmp");
    std::fs::write(&temp, script)?;
    std::fs::rename(&temp, file)
}

/// The line under the field.
fn count(script: &str, words_a_minute: u32) -> String {
    match roll::words(script) {
        0 => "Type or paste your script".into(),
        n => format!(
            "{n} {} · about {} min",
            if n == 1 { "word" } else { "words" },
            roll::minutes(n, words_a_minute)
        ),
    }
}

fn sheet(ui: &Ui, look: Look, line: &str, ready: bool) -> Result<Node> {
    let mut parts: Parts = vec![(
        PAD + 4,
        18,
        text(ui, "Teleprompter", 17., 600, 300, look.ink())?,
    )];
    let close = rect(28, 28, look.tile(), 14.)?
        .keyed(CLOSE)
        .accessible("Close", Role::Button)
        .with_children(vec![center(
            0,
            0,
            28,
            28,
            ui.symbol('\u{e8bb}', 10., look.ink())?,
        )])?;
    parts.push((W - PAD - 28, 14, close));
    let [x, y, w, h] = FIELD;
    parts.push((x, y, rect(w, h, FIELD_INK, 8.)?));
    let line = text(ui, line, 13., 500, W - 2 * PAD, look.muted())?.keyed(COUNT);
    parts.push((PAD + 4, y + h + 12, line));
    let foot = H - PAD - ROW;
    let mut button = |x: u32, key: usize, title: &str, fill: u32, ink: u32| -> Result<()> {
        let label = text(ui, title, 13., 500, 80, ink)?.keyed(key + 1);
        let node = rect(96, ROW, fill, ROW as f32 / 2.)?
            .keyed(key)
            .accessible(title, Role::Button)
            .with_children(vec![center(0, 0, 96, ROW, label)])?;
        parts.push((x, foot, node));
        Ok(())
    };
    button(PAD, PASTE, "Paste", look.tile(), look.ink())?;
    button(PAD + 104, CLEAR, "Clear", look.tile(), look.ink())?;
    let (fill, ink) = if ready {
        (BLUE, 0xffffffff)
    } else {
        (look.tile(), look.muted())
    };
    button(W - PAD - 96, START, "Start", fill, ink)?;
    look.sheet(W, H, RADIUS, parts)
}

/// Esc leaves (a box of many lines would otherwise ask its parent to close), and Ctrl+A takes
/// everything.
unsafe extern "system" fn keys(
    edit: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    sheet: usize,
) -> LRESULT {
    // SAFETY: our own edit control on its thread; `sheet` is our window behind it.
    unsafe {
        if msg == WM_KEYDOWN && w.0 == usize::from(VK_ESCAPE.0) {
            let _ = PostMessageW(Some(HWND(sheet as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            return LRESULT(0);
        }
        if msg == WM_KEYDOWN && w.0 == usize::from(VK_A.0) && GetKeyState(VK_CONTROL.0.into()) < 0 {
            SendMessageW(edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
            return LRESULT(0);
        }
        // No beep for the keys handled above.
        if msg == WM_CHAR && matches!(w.0, 1 | 27) {
            return LRESULT(0);
        }
        DefSubclassProc(edit, msg, w, l)
    }
}

/// The text in the box, lines ending in "\n".
fn typed(edit: &TextBox) -> String {
    String::from_utf16_lossy(&edit.text()).replace("\r\n", "\n")
}
fn put(edit: HWND, message: u32, script: &str) {
    let script = HSTRING::from(script.replace("\r\n", "\n").replace('\n', "\r\n"));
    // SAFETY: a synchronous call on our own control with a string that outlives it.
    unsafe {
        if message == WM_SETTEXT {
            let _ = SetWindowTextW(edit, &script);
        } else {
            SendMessageW(
                edit,
                message,
                Some(WPARAM(1)),
                Some(LPARAM(script.as_ptr() as isize)),
            );
        }
    }
}

/// Starts the strip anew: one that is open closes first.
fn start() {
    if glass_sys::preview::ask(super::STRIP).unwrap_or(false) {
        for _ in 0..50 {
            if glass_sys::preview::single(super::STRIP).is_ok_and(|one| one.is_some()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let _ = glass_sys::preview::launch_surface("prompter");
}

/// The sheet, until it is closed. Never over a game.
pub fn window() -> Result<()> {
    let Some(_one) = glass_sys::preview::single("PrompterScript")? else {
        return Ok(());
    };
    let Some(file) = path() else { return Ok(()) };
    if glass_sys::desktop::game_holds_screen() {
        return Ok(());
    }
    glass_sys::tint::load();
    glass_sys::tint::draw_as(Some(glass_sys::tint::Surface::Menus));
    let ui = Ui::new()?;
    let settings = glass_core::shared()?;
    let motion = || Motion::current(Preset::Snappy, "menus", |k| settings.get(k));
    let words_a_minute = super::saved_speed(&settings);
    let wall = glass_sys::preview::wallpaper_tone().unwrap_or(0x808890);
    let look = Look::new(|k| settings.get(k), wall);
    let loaded = load(&file);
    // An unreadable file stays as it is until he types something of his own.
    let broken = loaded.is_err();
    let script = loaded.ok().flatten().unwrap_or_default();
    let mut line = if broken {
        "Couldn't read the saved script".into()
    } else {
        count(&script, words_a_minute)
    };
    let mut ready = !script.trim().is_empty();
    let first = sheet(&ui, look, &line, ready)?;
    let (w, h) = first.size();
    let mut host = ui.host(Kind::Popup, &first, 0, false)?;
    host.animate_close();
    let s = host.scale();
    let px = |v: u32| (v as f32 * s).round() as i32;
    let area = work();
    let at = [
        (area[0] + area[2] - px(w)) / 2,
        (area[1] + area[3] - px(h)) / 2,
    ];
    host.place(at, 0., 0)?;
    let m = px(MARGIN);
    let plate = [at[0] + m, at[1] + m, px(w) - 2 * m, px(h) - 2 * m];
    let look = look.on(glass_ui::tone_at(plate, s));
    host.set_tree(sheet(&ui, look, &line, ready)?)?;
    let hidden = keep_from_captures(host.hwnd(), true) && host.capture_excluded()?;
    fx::prepare(&host, fx::SHEET)?;
    let focus = host.show_menu()?;
    if !host.visible() {
        return Ok(());
    }
    let mut input = Input::default();
    let targets = [PASTE, CLEAR, START, CLOSE];
    let opened = host.batched(|h| {
        fx::open(h, [0.5, 0.5], motion())
            .map(drop)
            .map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
    })?;
    crate::cli::settle(&mut host, &mut input, &opened)?;
    // The box lives in its own small window over the field, which stays above the sheet.
    let [fx_, fy, fw, fh] = FIELD;
    let field = Node::leaf(
        fw,
        fh,
        Paint::Rect {
            argb: FIELD_INK,
            radius: 8.,
            border: None,
        },
    )?;
    let mut holder: Host = ui.host(Kind::Bar, &field, 0, false)?;
    holder.place([at[0] + px(MARGIN + fx_), at[1] + px(MARGIN + fy)], 0., 0)?;
    // SAFETY: both are our windows of this thread.
    unsafe {
        SetWindowLongPtrW(holder.hwnd(), GWLP_HWNDPARENT, host.hwnd().0 as isize);
    }
    let hidden = hidden && keep_from_captures(holder.hwnd(), true);
    holder.show_inactive()?;
    let edit = TextBox::many_lines(
        &mut holder,
        "Script",
        [8, 8, fw as i32 - 16, fh as i32 - 16],
        roll::LIMIT as u32,
    )?;
    let hidden = hidden && keep_from_captures(edit.backing(), true);
    let mut changed = false;
    let paint = |host: &mut Host, line: &str, ready| -> Result<()> {
        host.animate_tree(sheet(&ui, look, line, ready)?, motion())?;
        Ok(())
    };
    if hidden {
        put(edit.hwnd(), WM_SETTEXT, &script);
        // SAFETY: our own control; the subclass goes before the control does.
        unsafe {
            SetWindowSubclass(edit.hwnd(), Some(keys), 4, host.hwnd().0 as usize).ok()?;
            SendMessageW(edit.hwnd(), EM_SETMODIFY, Some(WPARAM(0)), None);
        }
        edit.show();
        edit.focus(true)?;
    } else {
        (line, ready) = ("Windows can't hide this. Not shown.".into(), false);
        paint(&mut host, &line, ready)?;
    }
    let mut checked = Instant::now();
    let go = 'open: loop {
        Input::wait_events(Some(&host), &[], Duration::from_secs(1))?;
        if checked.elapsed() >= Duration::from_secs(1) {
            checked = Instant::now();
            if glass_sys::desktop::game_holds_screen() {
                break false;
            }
        }
        while let Some(event) = input.poll(&mut host, &targets)? {
            match event {
                Event::Activate(PASTE) if hidden => {
                    if let Some(pasted) = glass_sys::lyrics_paste::read() {
                        put(edit.hwnd(), EM_REPLACESEL, &pasted);
                        edit.focus(true)?;
                    }
                }
                Event::Activate(CLEAR) if hidden => {
                    put(edit.hwnd(), WM_SETTEXT, "");
                    changed = true;
                    (line, ready) = (count("", words_a_minute), false);
                    let _ = save(&file, "");
                    paint(&mut host, &line, ready)?;
                    edit.focus(true)?;
                }
                Event::Activate(START) if ready => break 'open true,
                Event::Activate(CLOSE) | Event::Close => break 'open false,
                _ => {}
            }
        }
        // SAFETY: a flag of our own control.
        if hidden && unsafe { SendMessageW(edit.hwnd(), EM_GETMODIFY, None, None) }.0 != 0 {
            // SAFETY: as above.
            unsafe { SendMessageW(edit.hwnd(), EM_SETMODIFY, Some(WPARAM(0)), None) };
            changed = true;
            let now = typed(&edit);
            let next = (count(&now, words_a_minute), !now.trim().is_empty());
            if next != (line.clone(), ready) {
                (line, ready) = next;
                paint(&mut host, &line, ready)?;
            }
        }
    };
    let text_now = hidden.then(|| typed(&edit));
    // SAFETY: the subclass added above.
    unsafe {
        let _ = RemoveWindowSubclass(edit.hwnd(), Some(keys), 4);
    }
    edit.focus(false)?;
    drop(edit);
    holder.park();
    drop(holder);
    if let Some(script) = text_now
        && changed
        && !(broken && script.trim().is_empty())
    {
        save(&file, &script)?;
    }
    let end = host.batched(|h| {
        let mut t = h.anchored(crate::BODY, [0.5, 0.5])?;
        fx::close(h, &mut t, motion())
    })?;
    crate::cli::settle(&mut host, &mut input, &end)?;
    drop(focus);
    if go {
        start();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_is_saved_cleared_and_a_broken_file_is_left_alone() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("glass-prompter-{}", std::process::id()));
        let file = dir.join("teleprompter.txt");
        assert_eq!(load(&file)?, None);
        save(&file, "Hello\nthere")?;
        assert_eq!(load(&file)?.as_deref(), Some("Hello\nthere"));
        std::fs::write(&file, [0xff, 0xfe, 0x00])?;
        let error = load(&file).expect_err("not text");
        assert!(
            error.kind() == io::ErrorKind::InvalidData && !error.to_string().contains('\u{fffd}')
        );
        assert_eq!(std::fs::read(&file)?, [0xff, 0xfe, 0x00]);
        save(&file, "  \n")?;
        assert_eq!(load(&file)?, None);
        save(&file, "")?;
        std::fs::remove_dir_all(dir)?;
        assert_eq!(count("", 130), "Type or paste your script");
        assert_eq!(count("one", 130), "1 word · about 1 min");
        assert_eq!(count(&"w ".repeat(412), 130), "412 words · about 4 min");
        Ok(())
    }
    /// Set GLASS_PICTURES to a folder to keep the pictures.
    #[test]
    fn the_sheet_fits_light_and_dark() -> Result<()> {
        let ui = Ui::new_proof()?;
        let keep = std::env::var_os("GLASS_PICTURES").map(PathBuf::from);
        for (shade, tone) in [("light", 0xf2ead8), ("dark", 0x161a3a)] {
            for percent in [100, 200] {
                let tree = sheet(
                    &ui,
                    Look::new(|_| None, tone),
                    "412 words · about 4 min",
                    true,
                )?;
                assert_eq!(tree.size(), (W + 2 * MARGIN, H + 2 * MARGIN));
                let pixels = ui.offscreen(&tree, percent)?;
                if let Some(dir) = &keep {
                    let (w, h) = tree.size();
                    let name = dir.join(format!("prompter-sheet-{shade}-{percent}.png"));
                    glass_ui::diagnostics::png(
                        &name,
                        w * percent / 100,
                        h * percent / 100,
                        pixels,
                    )?;
                }
            }
        }
        // The field's windows can all be kept out of screen reads.
        let field = Node::leaf(FIELD[2], FIELD[3], Paint::Empty)?;
        let mut holder = ui.host(Kind::Bar, &field, 100, false)?;
        assert!(keep_from_captures(holder.hwnd(), true) && holder.capture_excluded()?);
        let edit = TextBox::many_lines(&mut holder, "Script", [8, 8, 100, 60], 100)?;
        assert!(keep_from_captures(edit.backing(), true));
        put(edit.hwnd(), WM_SETTEXT, "a\nb");
        assert_eq!(typed(&edit), "a\nb");
        Ok(())
    }
}
