//! The snippets palette (Ctrl+Alt+V; replaces V1's type-to-expand keyboard hook): a card near the
//! top of the screen, type to find a snippet (fuzzy, recent first), Enter or a click types it into
//! the app you were in, with {date} {time} {clipboard} filled in. Its own thread and Ui, like the
//! note card; no keyboard hook. Nothing typed or chosen is logged.
use super::look::*;
use crate::extras::live;
use crate::extras::os::{self, Gate};
use crate::extras::v2::{self, Snippet};
use glass_ui::{Event, Input, Kind, Role, Ui};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use windows::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

const W: u32 = 460;
const ROWS: usize = 7;
const ROW: u32 = 48;
const H: u32 = 70 + ROWS as u32 * ROW + 40;
static OPEN: AtomicBool = AtomicBool::new(false);
/// On screen (or opening), so the app doesn't trim memory under it.
pub fn showing() -> bool {
    OPEN.load(Ordering::SeqCst)
}

/// Opens the palette unless it is open; `used` gets the inserted snippet's code.
pub fn open(
    list: Vec<Snippet>,
    recent: Vec<String>,
    t: Theme,
    gate: Gate,
    used: impl FnOnce(String) + Send + 'static,
) {
    if OPEN.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("modepicker-palette".into())
        .spawn(move || {
            // SAFETY: the window you were typing in, to give the keys back to.
            let back = unsafe { GetForegroundWindow() };
            let pick = run(&list, &recent, t).ok().flatten();
            OPEN.store(false, Ordering::SeqCst);
            if let Some(s) = pick {
                // SAFETY: handing focus back to the window that had it a moment ago.
                unsafe {
                    let _ = SetForegroundWindow(back);
                }
                std::thread::sleep(Duration::from_millis(80));
                let (date, time) = live::date_time();
                let clip = os::clipboard_text().unwrap_or_default();
                live::type_text(gate, &v2::expand(&s.text, &date, &time, &clip));
                used(s.code);
            }
        });
}

fn render(
    ui: &Ui,
    t: Theme,
    list: &[Snippet],
    shown: &[usize],
    query: &str,
    sel: usize,
    hover: Option<usize>,
) -> Result<Frame> {
    let mut c = Canvas::new(ui, t, hover, 0);
    c.text(16, 14, W - 32, "SNIPPETS", OVERLINE, t.muted)?;
    c.rect(16, 32, W - 32, 30, t.card, 10.)?;
    let q = if query.is_empty() {
        "Type to find a snippet…".to_owned()
    } else {
        format!("{query}|")
    };
    c.text_mid(
        28,
        32,
        W - 56,
        30,
        &q,
        MENU,
        if query.is_empty() { t.muted } else { t.text },
    )?;
    let mut y = 70;
    for (n, i) in shown.iter().take(ROWS).enumerate() {
        let s = &list[*i];
        let id = c.key();
        let on = n == sel;
        let fill = if on {
            t.card_on
        } else if c.hot(id) {
            t.card_hover
        } else {
            0
        };
        c.rect(12, y, W - 24, ROW - 4, fill, 12.)?;
        let title = if s.folder.is_empty() {
            s.code.clone()
        } else {
            format!("{} › {}", s.folder, s.code)
        };
        c.text(26, y + 5, W - 52, &title, MENU_BOLD, t.text)?;
        let body: String = s.text.replace('\n', " ⏎ ").chars().take(70).collect();
        c.text(26, y + 23, W - 52, &body, ROW_DESC, t.muted)?;
        c.hit(
            id,
            [12, y, W - 24, ROW - 4],
            super::Act::Dismiss,
            &title,
            Role::Button,
        )?;
        y += ROW;
    }
    if shown.is_empty() {
        c.text_mid(26, y, W - 52, ROW, "No snippet matches", MENU, t.muted)?;
    }
    let foot = "Enter types it · ↑↓ to choose · Esc closes";
    c.text_mid(16, H - 34, W - 32, 22, foot, FOOTER, t.muted)?;
    c.finish(W, H, 15., 0)
}

/// In the middle, a fifth of the way down. `w`: with the shadow.
pub(super) fn origin(wa: windows::Win32::Foundation::RECT, w: u32, s: f32) -> [i32; 2] {
    let px = |v: u32| (v as f32 * s).round() as i32;
    [
        (wa.left + wa.right - px(w)) / 2,
        wa.top + (wa.bottom - wa.top) / 5 - px(OUTER),
    ]
}

fn run(list: &[Snippet], recent: &[String], mut t: Theme) -> Result<Option<Snippet>> {
    let _live = LiveGlass::on();
    let ui = Ui::new()?;
    let mut query = String::new();
    let mut sel = 0;
    let mut hover = None;
    let mut shown = v2::palette(list, &query, recent);
    let mut f = render(&ui, t, list, &shown, &query, sel, hover)?;
    let mut host = ui.host(Kind::Popup, &f.tree, 0, false)?;
    let s = host.scale();
    let at = origin(glass_sys::desktop::work_area()?, f.tree.size().0, s);
    host.place(at, 0., 0)?;
    t = t.toned(tone_behind(t, &f, s, at));
    f = render(&ui, t, list, &shown, &query, sel, hover)?;
    host.set_tree(f.tree.clone())?;
    f.install(&host)?;
    let mut keys = f.keys();
    let focus = host.show_menu()?;
    let mut input = super::app::click_input();
    input.search_keys();
    loop {
        Input::wait(&host, Duration::from_millis(250))?;
        let mut dirty = false;
        while let Some(e) = input.poll(&mut host, &keys)? {
            match e {
                Event::Close => return Ok(None),
                Event::Hover(h) => {
                    hover = h;
                    dirty = true;
                }
                Event::Activate(id) => {
                    let n = keys.iter().position(|k| *k == id).unwrap_or(0);
                    return Ok(shown.get(n).map(|i| list[*i].clone()));
                }
                Event::Character(ch) if ch >= 32 && ch != 127 => {
                    if let Some(c) = char::from_u32(u32::from(ch)) {
                        query.push(c);
                        dirty = true;
                    }
                }
                Event::Cancel => match input.command() {
                    Some((k, _, _)) if k == VK_RETURN.0 => {
                        return Ok(shown.get(sel).map(|i| list[*i].clone()));
                    }
                    Some((k, _, _)) if k == VK_BACK.0 => {
                        query.pop();
                        dirty = true;
                    }
                    Some((k, _, _)) if k == VK_DOWN.0 || k == VK_TAB.0 => {
                        sel = (sel + 1).min(shown.len().min(ROWS).saturating_sub(1));
                        dirty = true;
                    }
                    Some((k, _, _)) if k == VK_UP.0 => {
                        sel = sel.saturating_sub(1);
                        dirty = true;
                    }
                    Some((k, true, _)) if k == VK_V.0 => {
                        query.push_str(
                            os::clipboard_text()
                                .unwrap_or_default()
                                .lines()
                                .next()
                                .unwrap_or(""),
                        );
                        dirty = true;
                    }
                    Some((k, _, _)) if k == VK_SPACE.0 => {
                        query.push(' ');
                        dirty = true;
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        if focus.lost() {
            return Ok(None);
        }
        if dirty {
            let before = shown.clone();
            shown = v2::palette(list, &query, recent);
            if shown != before {
                sel = 0;
            }
            let f = render(&ui, t, list, &shown, &query, sel, hover)?;
            host.set_tree(f.tree.clone())?;
            f.install(&host)?;
            keys = f.keys();
        }
    }
}
