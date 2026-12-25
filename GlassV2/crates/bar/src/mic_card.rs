//! The card under the bar's mic / camera dots: what uses them, and one button that mutes.
use super::activity_draw::{Hit, card_plate};
use super::*;
/// Mutes; `MIC_BUTTON + 1` unmutes, so a press does what the button said.
pub(crate) const MIC_BUTTON: usize = 1150;
/// shortcut: mutes the default communications mic only, list mics if an app records from
/// another one. The camera has no app name (Windows gives the bar only on or off).
pub(crate) fn mic_card(ui: &Ui, s: &Settings, d: &Data) -> Result<(Node, Vec<Hit>)> {
    let light = s.enabled(LIGHT);
    let muted = d.mic_muted;
    let tone = 0xff8e8e93;
    let (fill, ink, _) = album_plate(tone, light, true);
    let soft = |a: u32| (ink & 0xffffff) | (a << 24);
    let (left, right) = (30, CARD - 20);
    let mut c = Scene::new(rect(10, 10, CARD - 10, 1000));
    let mut hits = Vec::new();
    let mut y = 24;
    let mic = (d.mic || muted).then(|| {
        let (title, mark, rgb) = if muted {
            ("Microphone muted", '\u{ec54}', 0xffff9e34)
        } else {
            ("Microphone", '\u{e720}', 0xffff9e34)
        };
        let apps = if !d.mic {
            ""
        } else if d.mic_apps.is_empty() {
            "In use"
        } else {
            &d.mic_apps
        };
        (title, mark, rgb, apps)
    });
    let camera = d
        .camera
        .then_some(("Camera", '\u{e722}', 0xff37d26b, "In use"));
    let rows = [mic, camera].into_iter().enumerate();
    for (i, row) in rows.filter_map(|(i, r)| r.map(|r| (i, r))) {
        let (title, mark, rgb, by) = row;
        let id = 1140 + 4 * i;
        let disc = rect(left, y + 7, 30, 30);
        c.add(disc, id, rgb, 15.)?;
        // Dark on both bright discs.
        c.centered(disc, glyph(ui, mark, 14., 0xff16181d)?.keyed(id + 1))?;
        let x = disc.end() + 12;
        let name = ui.label(title, 14., 600, right - x, false, ink)?;
        let h = name.size().1;
        if by.is_empty() {
            c.place(x, y + (44 - h) / 2, name.keyed(id + 2))?;
        } else {
            let by = ui.label(by, 12., 400, right - x, false, quiet(ink, 180))?;
            let top = y + (44 - h - by.size().1) / 2;
            c.place(x, top, name.keyed(id + 2))?;
            c.place(x, top + h, by.keyed(id + 3))?;
        }
        y += 48;
    }
    // (Settings > "Change settings from Control Center" off: the card only shows.)
    if mic.is_some() && s.options.get("live_controls").is_none_or(|v| v != "0") {
        let (id, text) = if muted {
            (MIC_BUTTON + 1, "Unmute mic")
        } else {
            (MIC_BUTTON, "Mute mic")
        };
        let r = rect(left, y + 6, right - left, 38);
        let mut g = Scene::new(r);
        g.centered(
            r,
            ui.label(text, 14., 600, r.w - 24, false, ink)?
                .keyed(id + 2),
        )?;
        c.place(
            r.x,
            r.y,
            g.finish(
                shape(r, soft(26), 19., None)?
                    .keyed(id)
                    .accessible(text, Role::Button),
            )?,
        )?;
        hits.push((id, [r.x, r.y, r.w, r.h]));
        y += 50;
    }
    y += 8;
    Ok((card_plate(s, c, y, fill, tone)?, hits))
}
/// The plate's right edge in the card frame.
const CARD: u32 = 10 + super::activity_draw::CARD_W;

#[test]
fn the_mic_card_says_what_listens_and_keeps_its_button_inside() -> Result<()> {
    let ui = Ui::new_proof()?;
    let s = Settings::default();
    let long = "An app with a very long name that never fits, and another one after it".to_string();
    // (mic, muted, camera, apps) -> the rows (mic, camera) and the button.
    for (mic, muted, camera, apps, rows, button) in [
        (true, false, true, "Chrome", [true, true], Some(MIC_BUTTON)),
        (true, false, false, &long, [true, false], Some(MIC_BUTTON)),
        (
            true,
            true,
            false,
            "Chrome",
            [true, false],
            Some(MIC_BUTTON + 1),
        ),
        (false, true, false, "", [true, false], Some(MIC_BUTTON + 1)),
        (false, false, true, "", [false, true], None),
    ] {
        let d = Data {
            mic,
            mic_muted: muted,
            camera,
            mic_apps: apps.into(),
            ..Data::default()
        };
        // Everything is placed inside the plate or the card fails to build.
        let (tree, hits) = mic_card(&ui, &s, &d)?;
        let host = ui.host(glass_ui::Kind::Bar, &tree, 200, false)?;
        assert_eq!([1140, 1144].map(|id| host.layer(id).is_ok()), rows);
        assert_eq!(hits.first().map(|h| h.0), button);
        let (w, h) = tree.size();
        for (id, [x, y, bw, bh]) in hits {
            assert!(x >= 30 && x + bw + 30 <= w && y + bh + 18 <= h);
            assert!(matches!(host.feedback(id), glass_ui::Feedback::Engine(_)));
        }
    }
    Ok(())
}
#[test]
fn no_mute_button_when_glass_may_not_change_settings() -> Result<()> {
    let ui = Ui::new_proof()?;
    let d = Data {
        mic: true,
        ..Data::default()
    };
    for (value, buttons) in [(None, 1), (Some("1"), 1), (Some("0"), 0)] {
        let mut s = Settings::default();
        if let Some(v) = value {
            s.options.insert("live_controls".into(), v.into());
        }
        assert_eq!(mic_card(&ui, &s, &d)?.1.len(), buttons, "{value:?}");
    }
    Ok(())
}
