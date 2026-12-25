use super::*;
use crate::listening::{Page::*, canonical, now_ms};
pub(super) fn render(
    ui: &Ui,
    plate: &mut Scene,
    local: &super::Player,
    h: u32,
    ink: u32,
) -> Result<()> {
    let v = &local.listening;
    let tint = |a: u32| (ink & 0xffffff) | (a << 24);
    let page = v.page;
    // What a page says is its own layer: the last page's words fade out under it.
    let own = |id: usize, n: usize| face(page as usize * 10_000 + id, n);
    let heading = match page {
        Tools => "Listening tools",
        Queue => "Up next",
        History => "Recent plays",
        Devices => "Listen on",
        Account => "Spotify",
        Receiver => "Soloist",
        Snapshot => "Save playlist",
        Player => "",
    };
    if page != Player {
        plate.place(
            68,
            26,
            ui.label(heading, 16., 600, 196, false, ink)?
                .keyed(own(909, 0)),
        )?;
        let detail = match page {
            Account if v.connected => "Spotify connected",
            Account => "Set your Client ID in Glass Settings",
            Receiver if v.returned => "Return to your previous device",
            Receiver if v.receiver => "Choose the paired Glass receiver",
            Receiver => "Start Soloist as Glass receiver",
            Queue | History | Devices if v.count() == 0 && !v.busy => "Nothing available",
            _ => "",
        };
        if !detail.is_empty() {
            plate.centered(
                rect(26, 82, 288, 38),
                ui.label(detail, 14., 500, 282, false, ink)?
                    .keyed(own(910, 0)),
            )?
        }
        let hint = if !v.status.is_empty() {
            v.status.to_string()
        } else {
            match page {
                History => format!("{} min ago  ·  Tap a song to queue", v.minutes),
                Queue => "Tap a song to play it".into(),
                Devices => "Select a device to transfer playback".into(),
                Snapshot => "Private playlist  ·  Tap the name to edit".into(),
                _ => String::new(),
            }
        };
        if !hint.is_empty() {
            plate.centered(
                rect(26, h - 26, 288, 24),
                ui.label(&hint, 12., 400, 286, false, tint(210))?
                    .keyed(own(911, 0)),
            )?
        }
    }
    for (id, [x, y, w, height]) in v.areas(h) {
        if id == 885 && page == Player {
            continue;
        }
        let r = rect(x, y, w, height);
        let mut tile = Scene::new(r);
        let mut symbol = None;
        let text: String = match canonical(id) {
            880 if page == Player => {
                let next = v.queue.first().map(|t| t.name.as_str()).unwrap_or("Queue");
                let line = if v.status.is_empty() {
                    "Up next"
                } else {
                    v.status
                };
                tile.centered(
                    rect(x + 4, y + 2, 32, 32),
                    glyph(ui, '\u{e8fd}', 16., ink)?.keyed(own(id, 2)),
                )?;
                tile.place(
                    x + 40,
                    y + 1,
                    ui.label(line, 11., 400, w - 52, false, tint(215))?
                        .keyed(own(id, 3)),
                )?;
                tile.place(
                    x + 40,
                    y + 14,
                    ui.label(next, 13., 600, w - 52, false, ink)?
                        .keyed(own(id, 4)),
                )?;
                "Up next".into()
            }
            880 => "Queue".into(),
            881 => {
                if page == Player {
                    symbol = Some('\u{e81c}')
                }
                "Recent plays".into()
            }
            882 => {
                if page == Player {
                    symbol = Some('\u{e710}')
                }
                "Save playlist".into()
            }
            883 => {
                symbol = Some('\u{e70e}');
                "Listening tools".into()
            }
            884 => {
                symbol = Some('\u{e72b}');
                "Back".into()
            }
            885 => "Devices".into(),
            886 => "Soloist receiver".into(),
            887 => "Account".into(),
            888 => if v.connected {
                "Disconnect"
            } else {
                "Connect Spotify"
            }
            .into(),
            890 | 891 => {
                symbol = Some(if id == 890 { '\u{e76b}' } else { '\u{e76c}' });
                if id == 890 { "Previous" } else { "Next" }.into()
            }
            892 => "−5m".into(),
            893 => "+5m".into(),
            903 if v.editing => {
                let digits = format!("{:_<4}", v.clock);
                format!("{}:{}", &digits[..2], &digits[2..])
            }
            903 if v.clock.len() == 4 => format!("{}:{}", &v.clock[..2], &v.clock[2..]),
            903 => "Time".into(),
            894 => "From queue".into(),
            895 => "Top 20".into(),
            896 => {
                if v.editing {
                    format!("{}│", v.name)
                } else {
                    v.name.clone()
                }
            }
            897 => if v.uncertain {
                "Check Spotify before retrying"
            } else if v.saved {
                "Saved"
            } else {
                "Create private playlist"
            }
            .into(),
            898 => if v.returned {
                "Return playback"
            } else if v.receiver {
                "Play here"
            } else {
                "Check again"
            }
            .into(),
            899 => "Refresh queue".into(),
            867 => {
                if local.sleep_minutes == 0 {
                    "Sleep timer".into()
                } else {
                    format!("Sleep · {} min", local.sleep_minutes)
                }
            }
            900..=902 => {
                let i = v.offset + id - 900;
                if page == Devices {
                    let d = &v.devices[i];
                    format!("{}{}", if d.active { "✓  " } else { "" }, d.name)
                } else {
                    let t = &if page == History {
                        &v.history
                    } else {
                        &v.queue
                    }[i];
                    let prefix = if page == History {
                        format!("{}m  ", now_ms().saturating_sub(t.played_ms) / 60000)
                    } else {
                        format!("{}  ", i + 1)
                    };
                    format!("{prefix}{} · {}", t.name, t.artist)
                }
            }
            _ => continue,
        };
        if let Some(c) = symbol {
            tile.centered(r, glyph(ui, c, 16., ink)?.keyed(face(id, 0)))?
        } else if page != Player {
            tile.centered(
                r,
                ui.label(&text, 13., 500, w - 24, false, ink)?
                    .keyed(own(id, 1)),
            )?
        }
        let active = (page == Snapshot
            && (id == 895 && v.top || id == 894 && !v.top || id == 896 && v.editing))
            || id == 897 && !v.saved && !v.uncertain;
        // The chosen one keeps 35% on clear glass.
        let chosen = 60 + (0x59 - 60) * u32::from(glass()) / 100;
        let bg = tint(if active { chosen } else { 23 });
        plate.place(
            x,
            y,
            tile.finish(
                shape(r, bg, (height / 2) as f32, Some(tint(30)))?
                    .keyed(id)
                    .accessible(&text, Role::Button),
            )?,
        )?;
    }
    Ok(())
}
