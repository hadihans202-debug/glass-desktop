//! Extras v2's pages and popups (owner's picks, 2026-12-19), in V1's look: the Tools grid, Stay
//! awake, Cleanup, Notes, Snippets, Alert history, Refresh, Bluetooth, Apps, Wi-Fi check,
//! Hotkeys, Game clips, Snap layouts and Sound outputs. Rows reuse the panel's option rows.
use super::card::{Card, choice, ok};
use super::look::*;
use super::panel::{Page, Row, W, option_row, page_foot, page_head, row};
use super::{Act, DOT, Model, View, size};
use crate::extras::v2::{
    self, AWAKE_FOR, Clean, EQ, HOTKEYS, LAYOUTS, NET, QUIET, Until, fix_text,
};
use glass_ui::Role;

const PAD: u32 = 14;
const GAP: u32 = 12;
const INNER: u32 = W - 2 * PAD;
const BACK: &str = "Esc to go back";

fn page(overline: &str, heading: &str, rows: Vec<Row>, footer: &str) -> Page {
    Page {
        overline: overline.into(),
        heading: heading.into(),
        rows,
        footer: footer.into(),
        graph: false,
    }
}
fn flag_row(m: &Model, g: char, title: &str, desc: &str, key: &'static str, def: bool) -> Row {
    let on = m.more.settings.flag(key, def);
    let mut r = row(g, title, desc).act(Act::Flag(key, def));
    r.current = on;
    r.estimate = Some(if on { "On" } else { "Off" }.into());
    r
}
fn tagged(mut r: Row, on: bool, tag: &'static str) -> Row {
    r.current = on;
    r.tag = Some(tag);
    r
}

// ---- Tools: every v2 page as a tile ----

/// (glyph, title, page).
pub const TOOLS: [(char, &str, View); 13] = [
    ('\u{e708}', "Stay awake", View::Awake),
    ('\u{e74d}', "Cleanup", View::Cleanup),
    ('\u{e70b}', "Notes", View::Notes),
    ('\u{e70f}', "Snippets", View::Snippets),
    ('\u{e71d}', "Apps", View::Apps),
    ('\u{e701}', "Wi-Fi check", View::Wifi),
    ('\u{e702}', "Bluetooth", View::Bluetooth),
    ('\u{e7f4}', "Refresh rate", View::Refresh),
    ('\u{e767}', "Sound outputs", View::Outputs),
    ('\u{e714}', "Game clips", View::Clips),
    ('\u{f0e2}', "Snap layouts", View::Layouts),
    ('\u{e765}', "Hotkeys", View::Hotkeys),
    ('\u{e7ed}', "Alert history", View::AlertLog),
];
fn tool_status(m: &Model, v: View) -> String {
    let x = &m.more.v2;
    match v {
        View::Awake => match (&x.awake, x.awake_auto, m.more.awake) {
            (Some(r), _, _) => r.line(m.now_ms),
            (_, _, Some(mb)) => format!("Downloads {mb:.1} MB/s"),
            (_, Some(why), _) => why.into(),
            _ => "Off".into(),
        },
        View::Cleanup => match x.cleanup.values().sum::<u64>() {
            0 => "Look for space".into(),
            b => format!("{} to free", size(b)),
        },
        View::Notes => match x.notes.len() {
            0 => "Ctrl+Alt+N".into(),
            n => format!("{n} notes"),
        },
        View::Snippets => match x.snippets.len() {
            0 => "Ctrl+Alt+V".into(),
            n => format!("{n} saved"),
        },
        View::Bluetooth => match bt_rows(&x.bt, &m.more.bt).len() {
            0 => "None connected".into(),
            n => format!("{n} connected"),
        },
        View::Refresh => m
            .more
            .panel
            .as_ref()
            .map_or("Main screen".into(), |p| format!("{} Hz now", p.hz)),
        View::Wifi => match x.signal.last() {
            Some(s) => format!("Signal {s}%"),
            None => "Find what's wrong".into(),
        },
        View::Outputs => x
            .outputs
            .iter()
            .find(|o| o.2)
            // "Speakers (Realtek(R) Audio)" -> "Speakers": the tile is narrow.
            .map_or("Devices, EQ, mic".into(), |o| {
                o.1.split(" (").next().unwrap_or(&o.1).to_owned()
            }),
        View::Clips => match x.clips30 {
            Some(true) => "Last 30 s on".into(),
            _ => "Win+Alt+G".into(),
        },
        View::AlertLog => match x.snoozed_until.filter(|u| *u > m.now_ms) {
            Some(_) => "Snoozed".into(),
            None => format!("{} recent", x.alert_log.len()),
        },
        View::Apps => "CPU, GPU, memory".into(),
        View::Layouts => "Halves, thirds".into(),
        View::Hotkeys => "Ctrl+Alt keys".into(),
        _ => String::new(),
    }
}
/// The Tools grid: three tiles a row.
pub fn tools(c: &mut Canvas, m: &Model) -> Result<u32> {
    let t = c.t;
    let w = (INNER - 2 * GAP) / 3;
    let mut y = page_head(c, "MODEPICKER", "Tools")?;
    for (i, (g, title, v)) in TOOLS.iter().enumerate() {
        let col = i as u32 % 3;
        if col == 0 && i > 0 {
            y += 76 + 8;
        }
        let x = PAD + col * (w + GAP);
        let id = c.key();
        c.hover_rect(id, [x, y, w, 76], t.card, t.card_hover, 16.)?;
        c.disc(x + 10, y + 10, 28, t.card_on, Some(*g), TILE_ICON, t.text)?;
        c.text(x + 10, y + 42, w - 20, title, MENU_BOLD, t.text)?;
        let s = tool_status(m, *v);
        c.text(x + 10, y + 58, w - 20, &s, TILE_SUB, t.muted)?;
        c.hit(
            id,
            [x, y, w, 76],
            Act::Open(*v),
            &format!("{title}: {s}"),
            Role::Button,
        )?;
    }
    page_foot(c, y + 76, BACK)
}

// ---- The list pages ----

pub fn page_of(m: &Model, v: View) -> Page {
    let x = &m.more.v2;
    match v {
        View::Awake => {
            let run = x.awake;
            let mut rows: Vec<Row> = AWAKE_FOR
                .iter()
                .enumerate()
                .map(|(i, (label, until))| {
                    let on = match until {
                        Until::Downloads => m.more.awake.is_some(),
                        u => run.is_some_and(|r| r.until == *u),
                    };
                    let desc = match until {
                        Until::Downloads => "Then sleeps or hibernates as usual",
                        Until::Unplugged => "Ends when the charger comes out",
                        Until::Forever => "Until you turn it off here",
                        Until::Minutes(_) => "Then sleeps as usual",
                    };
                    let mut r = tagged(row('\u{e708}', *label, desc), on, "On");
                    r.act = Some(if on { Act::AwakeStop } else { Act::AwakeFor(i) });
                    match (until, m.more.awake, run) {
                        (Until::Downloads, Some(mb), _) => {
                            r.desc = format!("Downloads {mb:.1} MB/s")
                        }
                        (Until::Downloads, None, _) => {}
                        (_, _, Some(r0)) if on => r.desc = r0.line(m.now_ms),
                        _ => {}
                    }
                    r
                })
                .collect();
            rows.push(flag_row(
                m,
                '\u{e7f4}',
                "Keep the screen on too",
                "Off: only the PC stays awake",
                "awake_screen",
                false,
            ));
            rows.push(flag_row(
                m,
                '\u{e895}',
                "Stay awake on its own",
                "Calls, screen sharing, video, downloads",
                "awake_auto",
                true,
            ));
            let foot = match x.awake_auto {
                Some(why) if run.is_none() => format!("Awake now: {why}"),
                _ => "Stops by itself under 20% battery".into(),
            };
            page("STAY AWAKE", "Stay awake", rows, &foot)
        }
        View::Cleanup => {
            let mut rows: Vec<Row> = Clean::ALL
                .iter()
                .map(|c| {
                    let mut r = row(clean_glyph(*c), c.title(), c.desc()).act(Act::CleanAsk(*c));
                    r.estimate = Some(match x.cleanup.get(c) {
                        None => "…".into(),
                        Some(0) => "Clean".into(),
                        Some(b) => size(*b),
                    });
                    r
                })
                .collect();
            let weekly = crate::extras::SYSTEM
                .iter()
                .position(|s| s.key == "cleanup")
                .unwrap_or(0);
            let on = m.more.settings.feature("cleanup");
            let mut r = row(
                '\u{e787}',
                "Weekly cleanup",
                "Temp files on the charger, while you're away",
            )
            .act(Act::Setting(View::System, weekly, 0));
            r.estimate = Some(if on { "On" } else { "Off" }.into());
            rows.push(tagged(r, on, "On"));
            let freed: u64 = x.freed.iter().map(|f| f.1).sum();
            let foot = match x.freed.last() {
                Some((at, b)) => format!(
                    "Last: {} {}{DOT}{} freed in all",
                    size(*b),
                    v2::ago_text(m.now_ms, *at),
                    size(freed)
                ),
                None => "Nothing cleaned yet".into(),
            };
            page("CLEANUP", "Cleanup", rows, &foot)
        }
        View::Notes => {
            let q = &x.note_query;
            let mut rows = vec![
                row('\u{e710}', "New note", "Ctrl+Alt+N from anywhere").act(Act::Notes),
                row('\u{e77f}', "From the clipboard", "Saves what you copied").act(Act::NoteClip),
            ];
            if !q.is_empty() {
                rows.push(
                    row('\u{e721}', format!("“{q}”"), "Searching · click to clear")
                        .act(Act::NoteQuery),
                );
            }
            if x.notes.is_empty() {
                rows.push(row(
                    '\u{e70b}',
                    "No notes yet",
                    "Saved notes list here: type to search, click to pin",
                ));
            }
            for n in v2::notes_shown(&x.notes, q) {
                let first = n.text.lines().next().unwrap_or("");
                let g = match n.check {
                    Some(true) => '\u{e73a}',
                    Some(false) => '\u{e739}',
                    None => '\u{e70b}',
                };
                let mut desc = n.stamp.clone();
                if let Some(due) = v2::reminder(&n.stamp, &n.text) {
                    desc = format!("{desc}{DOT}reminder {}", &due[11..]);
                }
                let act = if n.check.is_some() {
                    Act::NoteFlip(n.line, false)
                } else {
                    Act::NoteFlip(n.line, true)
                };
                let mut r = row(g, fit(first, 40), desc).act(act);
                r.remove = Some(Act::NoteDeleteAsk(n.line, n.stamp.clone()));
                rows.push(tagged(r, n.pinned, "Pinned"));
            }
            rows.push(
                row(
                    '\u{e8e5}',
                    "Open the notes file",
                    "Plain text, yours to edit",
                )
                .act(Act::NotesFile),
            );
            let foot = if x.notes.is_empty() {
                "Start a line with [ ] for a checklist · \"remind me in 20 min\""
            } else {
                "Type to search · click a note to pin, an item to tick"
            };
            page("NOTES", "Notes", rows, foot)
        }
        View::Snippets => {
            let mut rows = vec![
                row('\u{e70f}', "Open the palette", "Ctrl+Alt+V in any app").act(Act::Palette),
                row(
                    '\u{e8e5}',
                    "Edit snippets",
                    "A plain text file · [Folder] groups them",
                )
                .act(Act::Snippets),
            ];
            for s in &x.snippets {
                let title = if s.folder.is_empty() {
                    s.code.clone()
                } else {
                    format!("{} › {}", s.folder, s.code)
                };
                rows.push(row(
                    '\u{e8c8}',
                    title,
                    fit(&s.text.replace('\n', " ⏎ "), 44),
                ));
            }
            page(
                "SNIPPETS",
                "Snippets",
                rows,
                "{date} {time} {clipboard} are filled in as you insert",
            )
        }
        View::AlertLog => {
            let quiet = m.more.settings.get("quiet_hours").unwrap_or("");
            let qi = QUIET.iter().position(|q| q.1 == quiet).unwrap_or(0);
            let snoozed = x.snoozed_until.filter(|u| *u > m.now_ms);
            let mut rows = vec![
                {
                    let mut r = row(
                        '\u{e708}',
                        "Quiet hours",
                        "Alerts wait, battery warnings still show",
                    )
                    .act(Act::Quiet);
                    r.estimate = Some(QUIET[qi].0.into());
                    r
                },
                match snoozed {
                    Some(u) => tagged(
                        row(
                            '\u{e916}',
                            "Snoozed",
                            format!(
                                "For {} more · click to wake them",
                                super::dur((u - m.now_ms) as f64 / 60_000.)
                            ),
                        )
                        .act(Act::Snooze(0)),
                        true,
                        "On",
                    ),
                    None => row(
                        '\u{e916}',
                        "Snooze alerts for 1 hour",
                        "Battery warnings still show",
                    )
                    .act(Act::Snooze(1)),
                },
                row('\u{e713}', "Choose alerts", "Switch each one on or off").go(View::Alerts),
            ];
            for (at, title) in x.alert_log.iter().rev() {
                rows.push(row('\u{e7ed}', title.clone(), v2::ago_text(m.now_ms, *at)));
            }
            let foot = if x.alert_log.is_empty() {
                "No alerts yet · never shown over a game"
            } else {
                "Newest first · never shown over a game"
            };
            page("ALERTS", "Alert history", rows, foot)
        }
        View::Refresh => {
            let p = m.more.panel.as_ref();
            let now = p.map_or("Main screen not found".into(), |p| {
                format!(
                    "{} Hz now{DOT}offers {}",
                    p.hz,
                    p.rates
                        .iter()
                        .map(i32::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            });
            let mut rows = vec![
                flag_row(
                    m,
                    '\u{e7f4}',
                    "Follow the power source",
                    "60 Hz on battery, highest on the charger",
                    "autohz",
                    false,
                ),
                row(
                    '\u{e7fc}',
                    "Games keep the highest rate",
                    "Always, while a game runs",
                ),
                row(
                    '\u{e713}',
                    "Windows' dynamic refresh rate",
                    "Opens Windows' display settings",
                )
                .act(Act::Settings("ms-settings:display-advanced")),
            ];
            let apps = m.stats.apps.as_ref().map(|a| a.value.clone());
            let mut names: Vec<(String, String)> =
                x.hz_rules.keys().map(|k| (k.clone(), k.clone())).collect();
            for h in apps.iter().flat_map(|a| a.cpu.iter().chain(&a.memory)) {
                if h.closable && !names.iter().any(|n| n.0.eq_ignore_ascii_case(&h.name)) {
                    names.push((h.name.to_lowercase(), h.label.clone()));
                }
            }
            for (name, label) in names.into_iter().take(8) {
                let rule = x.hz_rules.get(&name).copied();
                let mut r =
                    row('\u{e7f4}', label, "Click: Auto → Highest → 60 Hz").act(Act::HzRule(name));
                r.estimate = Some(match rule {
                    None => "Auto".into(),
                    Some(0) => "Highest".into(),
                    Some(hz) => format!("{hz} Hz"),
                });
                rows.push(r);
            }
            page("REFRESH RATE", "Refresh rate", rows, &now)
        }
        View::Bluetooth => {
            let mut rows = Vec::new();
            for (id, name, level) in &bt_rows(&x.bt, &m.more.bt) {
                let hist = x.bt_hist.get(name);
                let desc = match (level, hist.and_then(|h| h.first())) {
                    (Some(l), Some(f)) if hist.is_some_and(|h| h.len() > 1) => {
                        format!("{l}%{DOT}was {f}% · click to disconnect")
                    }
                    (Some(l), _) => format!("{l}%{DOT}click to disconnect"),
                    _ => "No battery reported · click to disconnect".into(),
                };
                // Only the sound panel's devices can be dropped from here.
                let (desc, act) = match id {
                    Some(id) => (desc, Act::BtDisconnect(id.clone())),
                    None => (
                        desc.replace("click to disconnect", "click for Bluetooth settings"),
                        Act::Settings("ms-settings:bluetooth"),
                    ),
                };
                let mut r = row('\u{e702}', name.clone(), desc).act(act);
                r.estimate = level.map(|l| format!("{l}%"));
                rows.push(r);
            }
            if rows.is_empty() {
                rows.push(row(
                    '\u{e702}',
                    "Nothing connected",
                    "Devices show here once they connect",
                ));
            }
            rows.push(
                row('\u{e713}', "Bluetooth settings", "Pair or remove devices")
                    .act(Act::Settings("ms-settings:bluetooth")),
            );
            page(
                "BLUETOOTH",
                "Batteries",
                rows,
                "Low battery alert at 20%, once per charge",
            )
        }
        View::Apps => apps_page(m),
        View::Hotkeys => {
            let clash = v2::hotkey_clash(
                &x.hotkeys
                    .iter()
                    .map(|h| (h.0, h.1.clone()))
                    .collect::<Vec<_>>(),
            );
            let mut rows: Vec<Row> = x
                .hotkeys
                .iter()
                .map(|(h, combo, ok_)| {
                    let rec = x.recording == Some(*h);
                    let desc = if rec {
                        "Press the new keys · Esc cancels".into()
                    } else if clash.contains(h) {
                        "Clashes with another key · click to change".into()
                    } else if !ok_ {
                        "Taken by another app · click to change".into()
                    } else {
                        "Click to change".to_owned()
                    };
                    let mut r = row('\u{e765}', h.title(), desc).act(Act::HotkeyRecord(*h));
                    r.estimate = Some(if rec { "…".into() } else { combo.clone() });
                    tagged(r, rec, "Recording")
                })
                .collect();
            rows.push(
                row('\u{e8a1}', "Cheat sheet", "Every Ctrl+Alt key at a glance").act(Act::Cheats),
            );
            rows.push(
                row(
                    '\u{e72c}',
                    "Back to the usual keys",
                    HOTKEYS.iter().map(|h| h.3).collect::<Vec<_>>().join(", "),
                )
                .act(Act::HotkeysReset),
            );
            page(
                "HOTKEYS",
                "Hotkeys",
                rows,
                "Needs Ctrl, Alt or Win with a letter, digit or F key",
            )
        }
        View::Clips => {
            let on = x.clips30;
            let r = row(
                '\u{e714}',
                "Keep the last 30 seconds",
                match on {
                    None => "Reading…",
                    Some(true) => "Game Bar records in the background",
                    Some(false) => "Off · turns Game Bar recording on",
                },
            )
            .act(Act::Flag("clips30", false));
            let mut r = tagged(r, on == Some(true), "On");
            r.estimate = on.map(|o| if o { "On" } else { "Off" }.into());
            let rows = vec![
                r,
                row(
                    '\u{e7fc}',
                    "Save a clip: Win+Alt+G",
                    "In the game, any time",
                ),
                row('\u{e8b7}', "Open Game Bar clips", "Videos › Captures")
                    .act(Act::Flag("clips_open", false)),
                row(
                    '\u{e714}',
                    "NVIDIA highlights",
                    "Fortnite's own clips, deleted after 5 days",
                )
                .act(Act::Clips),
            ];
            page(
                "GAME CLIPS",
                "Game clips",
                rows,
                "Uses a little GPU while games run",
            )
        }
        View::Layouts => {
            let rows = LAYOUTS
                .iter()
                .enumerate()
                .map(|(i, (name, f))| {
                    row(layout_glyph(*f), *name, "For the window you were in").act(Act::Layout(i))
                })
                .chain([row(
                    '\u{e765}',
                    "Windows' snap layouts",
                    "Win+Z on any window",
                )])
                .collect();
            page(
                "SNAP LAYOUTS",
                "Snap layouts",
                rows,
                "The panel closes and the window moves",
            )
        }
        View::Outputs => {
            let mut rows: Vec<Row> = x
                .outputs
                .iter()
                .map(|(id, name, def)| {
                    tagged(
                        row(
                            if crate::extras::is_headphones(name) {
                                '\u{e7f6}'
                            } else {
                                '\u{e767}'
                            },
                            name.clone(),
                            if *def {
                                "Playing here"
                            } else {
                                "Click to play here"
                            },
                        )
                        .act(Act::Output(id.clone())),
                        *def,
                        "Default",
                    )
                })
                .collect();
            rows.push(
                row(
                    '\u{e9e9}',
                    "Each app's output",
                    "Windows' mixer remembers it per app",
                )
                .act(Act::Mixer),
            );
            rows.push(flag_row(
                m,
                '\u{e7f6}',
                "Switch to headphones",
                "When they connect",
                "autohp",
                true,
            ));
            let mic = x.mic_muted.unwrap_or(false);
            rows.push(tagged(
                row(
                    '\u{e720}',
                    "Microphone",
                    if mic {
                        "Muted · click to unmute"
                    } else {
                        "On · click to mute"
                    },
                )
                .act(Act::MicMute),
                mic,
                "Muted",
            ));
            if x.eq_installed {
                for (i, (name, desc, _, _)) in EQ.iter().enumerate() {
                    rows.push(tagged(
                        row('\u{e9e9}', format!("EQ: {name}"), *desc).act(Act::Eq(i)),
                        x.eq == Some(i),
                        "On",
                    ));
                }
            } else {
                rows.push(
                    row(
                        '\u{e9e9}',
                        "EQ presets",
                        "Install Equalizer APO for system-wide EQ",
                    )
                    .act(Act::Source(
                        "https://sourceforge.net/projects/equalizerapo/".into(),
                    )),
                );
            }
            page(
                "SOUND",
                "Outputs",
                rows,
                "Windows remembers each app's own output in its mixer",
            )
        }
        _ => page("", "", Vec::new(), ""),
    }
}

pub fn clean_glyph(c: Clean) -> char {
    match c {
        Clean::Temp => '\u{e8a5}',
        Clean::Shaders => '\u{e7fc}',
        Clean::Browsers => '\u{e774}',
        Clean::RecycleBin => '\u{e74d}',
        Clean::Installers => '\u{e896}',
    }
}
fn layout_glyph(f: [f32; 4]) -> char {
    match f {
        [x, _, w, _] if x == 0. && w < 0.9 => '\u{e8a0}',
        [x, ..] if x > 0.4 => '\u{e8a1}',
        _ => '\u{f0e2}',
    }
}
fn fit(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_owned()
    } else {
        s.chars().take(n - 1).chain(['…']).collect()
    }
}

/// The calmed apps first, in one place (an app that went quiet can still be put back), then the
/// busiest; and the quieter ones, behind "More apps". While the order is `held` only the numbers
/// change: an app that is gone stays as a quiet row, a new one comes last.
pub fn listed_apps(x: &v2::Shown, a: &crate::stats::Apps) -> [Vec<v2::AppUse>; 2] {
    let mut list = v2::merge_apps(a);
    v2::sort_apps(&mut list, x.apps_by_battery);
    let quiet = |name: &str, label: &str| v2::AppUse {
        name: name.to_owned(),
        label: label.to_owned(),
        cpu: 0.,
        mem: 0,
        gpu: 0,
        endable: true,
    };
    let mut top: Vec<_> = (x.calm.iter())
        .map(|c| {
            let seen = list.iter().find(|u| u.name.eq_ignore_ascii_case(c));
            seen.cloned().unwrap_or_else(|| quiet(c, c))
        })
        .collect();
    let calm = |u: &v2::AppUse| x.calm.iter().any(|c| c.eq_ignore_ascii_case(&u.name));
    list.retain(|u| u.endable && !calm(u));
    if let Some(held) = &x.held {
        top.extend(list);
        let mut now = |u: &v2::AppUse| {
            let at = (top.iter()).position(|n| n.name.eq_ignore_ascii_case(&u.name));
            at.map_or_else(|| quiet(&u.name, &u.label), |i| top.remove(i))
        };
        let [first, mut second]: [Vec<_>; 2] =
            held.each_ref().map(|l| l.iter().map(&mut now).collect());
        second.extend(top);
        return [first, second];
    }
    let more = list.split_off(list.len().min(9));
    top.extend(list);
    [top, more]
}

fn apps_page(m: &Model) -> Page {
    let x = &m.more.v2;
    let Some(a) = m.stats.apps.as_ref().map(|a| a.value.clone()) else {
        return page(
            "APPS",
            "Apps",
            vec![row(
                '\u{e895}',
                "Looking…",
                "Measuring apps for a few seconds",
            )],
            BACK,
        );
    };
    let [top, more] = listed_apps(x, &a);
    let sort = if x.apps_by_battery {
        "Battery cost"
    } else {
        "Busiest"
    };
    let mut rows = vec![
        {
            let mut r = row(
                '\u{e8cb}',
                "Sort",
                "Busiest, or what costs the battery most",
            )
            .act(Act::AppsSort);
            r.estimate = Some(sort.into());
            r
        },
        row(
            '\u{e9f5}',
            "Free memory now",
            "Pages out idle apps · shows what came back",
        )
        .act(Act::AppTrim),
    ];
    let calm = |name: &str| x.calm.iter().any(|c| c.eq_ignore_ascii_case(name));
    let app = |u: &v2::AppUse| {
        let paused = x.paused.iter().any(|p| p.eq_ignore_ascii_case(&u.name));
        let mut desc = format!("CPU {:.0}%{DOT}{}", u.cpu, size(u.mem));
        if u.cpu == 0. && u.mem == 0 {
            desc = "Quiet now".into();
        }
        if u.gpu > 0 {
            desc.push_str(&format!("{DOT}RTX {}", size(u.gpu)));
        }
        let mut r = row(
            if paused { '\u{e769}' } else { '\u{e71d}' },
            u.label.clone(),
            desc,
        )
        .act(Act::AppTreeAsk(u.name.clone()));
        if x.apps_by_battery {
            r.estimate = Some(format!("~{:.1} W", u.drain()));
        }
        r.key = Some(app_key(x, &u.name));
        r.leaf = calm(&u.name);
        r.tries = if r.leaf {
            Some(("Undo", Act::AppCalm(u.name.clone(), false)))
        } else {
            (!paused && x.calm_offer.iter().any(|o| o.eq_ignore_ascii_case(&u.name)))
                .then(|| ("Calm", Act::AppCalm(u.name.clone(), true)))
        };
        r.icon = x.app_icons.get(&u.name.to_lowercase()).cloned();
        tagged(r, paused, "Paused")
    };
    rows.extend(top.iter().map(app));
    if !more.is_empty() {
        let (glyph, title, says) = if x.apps_more {
            ('\u{e70e}', "Fewer apps", "Hides the quieter ones".into())
        } else {
            let n = more.len();
            let s = if n == 1 { "" } else { "s" };
            (
                '\u{e70d}',
                "More apps",
                format!("{n} quieter app{s} open now"),
            )
        };
        rows.push(row(glyph, title, says).act(Act::AppsMore));
        if x.apps_more {
            rows.extend(more.iter().map(app));
        }
    }
    page(
        "APPS",
        "Apps",
        rows,
        "Click an app: pause, resume or end it with its helpers. Calm: it keeps running, cooler and slower, until you undo it or it closes.",
    )
}
/// An app row's own block of 64 keys, past every page's: the same app, the same row, until it
/// passes another one (`Shown::passed`).
pub fn app_key(x: &v2::Shown, name: &str) -> usize {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    let name = name.to_lowercase();
    (&name, x.passed.contains(&name)).hash(&mut h);
    10_000_000 + (h.finish() as u32 as usize) * 64
}

/// Wi-Fi check: the five steps, the signal graph, fix the broken part.
pub fn wifi(c: &mut Canvas, m: &Model) -> Result<u32> {
    let t = c.t;
    let x = &m.more.v2;
    let mut y = page_head(c, "WI-FI", "Wi-Fi check")?;
    // Signal over the last 20 minutes.
    let h = 64;
    c.rect(PAD, y, INNER, h, t.card, 14.)?;
    let now = x
        .signal
        .last()
        .map_or("Signal: reading…".into(), |s| format!("Signal {s}%"));
    c.text(PAD + 14, y + 8, INNER - 28, &now, MENU_BOLD, t.text)?;
    if x.signal.len() >= 2 {
        let (gw, gh) = (INNER - 28, 26);
        let n = x.signal.len() as f32 - 1.;
        let pts: Vec<(f32, f32)> = x
            .signal
            .iter()
            .enumerate()
            .map(|(i, s)| {
                (
                    1. + (gw as f32 - 2.) * i as f32 / n,
                    1. + (gh as f32 - 2.) * (1. - f32::from(*s) / 100.),
                )
            })
            .collect();
        let ink = t.ink(GREEN);
        let (pw, ph, px) = line_image(gw, gh, &pts, ink, alpha(ink, 0x30), &[], 3);
        c.image([PAD + 14, y + 30, gw, gh], pw, ph, px)?;
    } else {
        c.key();
    }
    y += h + GAP;
    let broken = x.net.as_ref().and_then(v2::first_broken);
    for (i, (n, name)) in NET.iter().enumerate() {
        let res = x.net.as_ref().and_then(|r| r[i]);
        let (g, desc) = match res {
            _ if x.net_running && res.is_none() => ('\u{e895}', "Checking…".to_owned()),
            None => ('\u{e9ce}', "Not checked".to_owned()),
            Some(true) => ('\u{e73e}', "Working".to_owned()),
            Some(false) => ('\u{e783}', format!("Not working · {}", fix_text(*n))),
        };
        let mut r = row(g, *name, desc);
        if broken == Some(*n) && !x.net_running {
            r = tagged(r.act(Act::WifiStep(*n)), true, "Fix");
        }
        y += option_row(c, PAD, y, INNER, 52, &r, true)? + 8;
    }
    let again = row(
        '\u{e72c}',
        "Check again",
        "Adapter, address, router, DNS, internet",
    )
    .act(Act::WifiCheck);
    y += option_row(c, PAD, y, INNER, 52, &again, true)? + 8;
    let auto = flag_row(
        m,
        '\u{e701}',
        "Fix it when it drops",
        "Only the broken part · never in a game",
        "wifi_auto",
        true,
    );
    y += option_row(c, PAD, y, INNER, 52, &auto, true)?;
    let foot = x.net_note.clone().unwrap_or_else(|| BACK.into());
    page_foot(c, y, &foot)
}

// ---- Popups ----

pub fn awake_for(line: &str) -> Card {
    Card::info("STAY AWAKE", "Staying awake", vec![ok(line.to_owned())])
}
pub fn awake_ended(why: &str) -> Card {
    Card::info(
        "STAY AWAKE",
        "Sleeping as usual again",
        vec![ok(why.to_owned())],
    )
}
/// Temp also cleans Windows' own temp folder, which is not counted.
pub fn clean_amount(c: Clean, bytes: u64) -> String {
    let least = if c == Clean::Temp { "at least " } else { "" };
    format!("{least}{}", size(bytes))
}
pub fn clean_ask(c: Clean, bytes: Option<u64>) -> Card {
    // One line per kind, no `_`: a new kind has to say what happens to its files.
    let (what, gone) = match c {
        Clean::Temp => (
            "Files over 3 days old, and clips over 5 days. Deleted for good",
            true,
        ),
        Clean::Shaders | Clean::Browsers => ("Deleted for good. Files in use stay", true),
        Clean::RecycleBin => ("Items deleted over 30 days ago are gone for good", true),
        Clean::Installers => (
            "They go to the Recycle Bin, so you can still get them back",
            false,
        ),
    };
    let space = match bytes {
        Some(b) if b >= 1 << 20 => clean_amount(c, b),
        _ => "the space".into(),
    };
    let mut k = Card::info(
        format!("CLEANUP{DOT}{}", c.title().to_uppercase()),
        format!("Free {space}?"),
        vec![
            choice(Some('\u{e74d}'), "Clean", what, Act::CleanRun(c)),
            super::card::not_now(),
        ],
    );
    k.warn = gone;
    k
}
pub fn note_ask(line: usize, stamp: String, title: &str) -> Card {
    Card::info(
        format!("NOTES{DOT}{stamp}"),
        "Delete this note?",
        vec![
            choice(
                Some('\u{e74d}'),
                "Delete",
                format!("\u{201c}{}\u{201d} leaves the notes file", fit(title, 32)),
                Act::NoteDelete(line, stamp.clone()),
            ),
            super::card::not_now(),
        ],
    )
}
pub fn cleaned(c: Clean, freed: u64) -> Card {
    let line = if freed == 0 {
        "Nothing to free (files in use stay)".to_owned()
    } else {
        format!("{} freed", size(freed))
    };
    Card::info(
        format!("CLEANUP{DOT}{}", c.title().to_uppercase()),
        "Done",
        vec![ok(line)],
    )
}
pub fn reminder(text: &str) -> Card {
    let mut k = Card::info(
        "REMINDER",
        fit(text.lines().next().unwrap_or(""), 40),
        vec![
            choice(
                Some('\u{e70b}'),
                "Open notes",
                "Your note",
                Act::Open(View::Notes),
            ),
            ok("Done"),
        ],
    );
    k.timeout_ms = 60_000;
    k
}
pub fn bt_low(name: &str, pct: u8) -> Card {
    let mut k = Card::info(
        format!("BLUETOOTH{DOT}{pct}%"),
        format!("{name} is low"),
        vec![ok("Charge it soon")],
    );
    k.warn = true;
    k
}
pub fn health(pct: u8) -> Card {
    Card::info(
        format!("BATTERY HEALTH{DOT}{pct}%"),
        format!("Battery health is now {pct}%"),
        vec![
            choice(
                Some('\u{e83f}'),
                "Battery log",
                "How long it lasts now",
                Act::Open(View::Session),
            ),
            ok("Keeping the limit at 80% slows wear"),
        ],
    )
}
pub fn app_ask(label: &str, name: &str, paused: bool) -> Card {
    Card::info(
        "APP",
        label.to_owned(),
        vec![
            if paused {
                choice(
                    Some('\u{e768}'),
                    "Resume",
                    "Picks up where it stopped",
                    Act::AppPause(name.into(), false),
                )
            } else {
                choice(
                    Some('\u{e769}'),
                    "Pause",
                    "Stops using CPU until you resume",
                    Act::AppPause(name.into(), true),
                )
            },
            choice(
                Some('\u{e711}'),
                "End it and its helpers",
                "Unsaved work is lost",
                Act::AppTree(name.into()),
            ),
            super::card::not_now(),
        ],
    )
}
pub fn paused(label: &str, on: bool, ok_: bool) -> Card {
    let t = match (on, ok_) {
        (true, true) => "Paused",
        (false, true) => "Resumed",
        _ => "Windows wouldn't allow it",
    };
    Card::info("APP", label.to_owned(), vec![ok(t)])
}
pub fn trimmed(before: u64, after: u64) -> Card {
    let back = after.saturating_sub(before);
    Card::info(
        "MEMORY",
        format!("{} MB freed", back),
        vec![ok(format!(
            "{} MB free now{DOT}apps load back as needed",
            after
        ))],
    )
}
pub fn wifi_fixed(n: v2::Net, works: bool, note: Option<&str>) -> Card {
    let name = NET.iter().find(|x| x.0 == n).map_or("Wi-Fi", |x| x.1);
    let line = note.map_or_else(
        || {
            if works {
                "Working again".to_owned()
            } else {
                "Still not working".to_owned()
            }
        },
        str::to_owned,
    );
    let mut k = Card::info(
        "WI-FI CHECK",
        format!("{name}: {}", if works { "fixed" } else { "not fixed" }),
        vec![ok(line)],
    );
    k.warn = !works;
    k
}
pub fn cheats(list: &[(String, String)]) -> Card {
    let mut k = Card::info(
        "HOTKEYS",
        "Cheat sheet",
        list.iter()
            .map(|(combo, what)| super::card::Choice {
                glyph: Some('\u{e765}'),
                title: combo.clone(),
                desc: what.clone(),
                current: false,
                act: None,
            })
            .collect(),
    );
    k.choices
        .push(ok("Change them in Settings › Hardware › Hotkeys"));
    k.timeout_ms = 60_000;
    k
}
pub fn eq_done(name: &str, ok_: bool) -> Card {
    Card::info(
        "SOUND",
        if ok_ {
            format!("EQ: {name}")
        } else {
            "EQ not changed".into()
        },
        vec![ok(if ok_ {
            "Equalizer APO applies it now"
        } else {
            "Equalizer APO's folder couldn't be written"
        })],
    )
}
pub fn layout_none() -> Card {
    Card::info(
        "SNAP LAYOUTS",
        "No window to move",
        vec![ok("Click the window first, then open ModePicker")],
    )
}
pub fn hotkey_taken(combo: &str) -> Card {
    let mut k = Card::info(
        "HOTKEYS",
        format!("{combo} is taken"),
        vec![ok("Another app holds it · pick other keys")],
    );
    k.warn = true;
    k
}
pub fn palette_empty() -> Card {
    Card::info(
        "SNIPPETS",
        "No snippets yet",
        vec![
            choice(
                Some('\u{e70f}'),
                "Add some",
                "Opens the snippets file",
                Act::Snippets,
            ),
            super::card::not_now(),
        ],
    )
}

/// A connected device as the Tools tile and the Bluetooth page list it: the id that
/// disconnects it, its name and its battery.
pub(super) type Device = (Option<String>, String, Option<u8>);
/// One list from both readers: the sound panel's devices and the battery reader's.
/// `battery` is the battery reader's (short) name of the device Windows calls `full`.
pub(super) fn bt_same(full: &str, battery: &str) -> bool {
    full.eq_ignore_ascii_case(battery)
        || crate::extras::bt_short(full).is_some_and(|s| s.eq_ignore_ascii_case(battery))
}
pub(super) fn bt_rows(
    known: &[(String, String, Option<u8>)],
    batteries: &[(String, u8)],
) -> Vec<Device> {
    let same = bt_same;
    let mut out: Vec<Device> = known
        .iter()
        .map(|(id, name, level)| {
            let battery = || batteries.iter().find(|b| same(&b.0, name)).map(|b| b.1);
            (Some(id.clone()), name.clone(), level.or_else(battery))
        })
        .collect();
    for (name, level) in batteries {
        if !known.iter().any(|k| same(&k.1, name)) {
            out.push((None, name.clone(), Some(*level)));
        }
    }
    out
}

#[test]
fn a_device_the_main_panel_shows_is_connected_on_the_tools_page_too() {
    let known = [("id1".to_owned(), "Headset".to_owned(), None)];
    let batteries = [("Headset".to_owned(), 90), ("Controller".to_owned(), 78)];
    assert_eq!(
        bt_rows(&known, &batteries),
        [
            (Some("id1".to_owned()), "Headset".to_owned(), Some(90)),
            (None, "Controller".to_owned(), Some(78)),
        ]
    );
    assert_eq!(bt_rows(&[], &batteries).len(), 2);
    // The battery reader shortens names (`bt_short`); the list keeps the full one.
    let long = [(
        "id2".to_owned(),
        "Xbox Wireless Controller".to_owned(),
        None,
    )];
    assert_eq!(bt_rows(&long, &[("Controller".to_owned(), 78)]).len(), 1);
}
