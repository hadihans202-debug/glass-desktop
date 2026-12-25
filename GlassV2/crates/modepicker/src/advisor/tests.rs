//! The advisor with a fake cloud: what each feature sends (no window titles, secrets masked),
//! what answers are kept, learning, risky actions, undo, timing; and hidden pictures of its pages
//! and cards. No real AI calls, no window, nothing changed on this PC.
use super::fake::{Fake, cloud, title};
use super::*;
use ai::Fail;

const KEY: &str = "AIzaSyD4fakefakefakefakefakefakefake9Q";

fn facts() -> Facts {
    let app = |name: &str, cpu: f64, mb: u64, window: bool| App {
        name: name.into(),
        label: name.into(),
        cpu,
        mb,
        window,
        background: !window,
        endable: true,
    };
    Facts {
        on_ac: false,
        pct: 55,
        watts_now: Some(14.2),
        health: Some(91),
        cycles: Some(120),
        limit: 100,
        mode: "Turbo".into(),
        slot: 1,
        powers: vec![("silent", 2), ("balanced", 0)],
        gpu: 1,
        hz: 120,
        rates: vec![60, 120],
        temp: 93,
        temps: vec![92; 12],
        cpu_total: 40.,
        ram: 70,
        apps: vec![
            app("chrome", 12., 900, true),
            app("Discord", 2., 400, true),
            app("Code", 5., 700, true),
            app("OneDrive", 1., 120, false),
        ],
        active: "Code".into(),
        runs: vec![Run {
            from: 100,
            to: 31,
            minutes: 190,
            end: "plugged",
            days_ago: 1,
        }],
        drive: Some(Drive {
            free: 20 << 30,
            total: 500 << 30,
            per_day: Some(2 << 30),
            d_free: Some(400 << 30),
        }),
        files: vec![
            File {
                path: r"C:\Users\u\Downloads\setup-game.exe".into(),
                bytes: 3 << 30,
                days: 60,
            },
            File {
                path: r"C:\Users\u\Videos\clip.mp4".into(),
                bytes: 2 << 30,
                days: 10,
            },
            File {
                path: r"C:\Users\u\Documents\Quarterly plan.docx".into(),
                bytes: 20 << 20,
                days: 100,
            },
            File {
                path: r"C:\Users\u\Downloads\from dan.r@example.com.zip".into(),
                bytes: 60 << 20,
                days: 40,
            },
        ],
        startup: vec![
            Startup {
                place: 0,
                name: "Spotify".into(),
                command: format!(r"C:\Spotify.exe --key={KEY}"),
                on: true,
                ok: true,
            },
            Startup {
                place: 1,
                name: "SecurityHealth".into(),
                command: "x".into(),
                on: true,
                ok: false,
            },
        ],
        drivers: vec!["DRV|DISPLAY|NVIDIA GeForce RTX 4070|NVIDIA|v32.0.15.6094|2024-08-01".into()],
        windows: "Windows 11 Pro 24H2 (build 26300)".into(),
        laptop: "ASUS ROG Zephyrus G14 GA403UV (BIOS 310)".into(),
        wifi: Some(Wifi {
            ssid: "HomeNet".into(),
            signal: 35,
            rx_mbps: 144.,
            tx_mbps: 72.,
            radio: "802.11ax".into(),
            band: "2.4 GHz".into(),
            channel: "6".into(),
        }),
        wifi_drops: 2,
        onedrive: true,
        account: "owner".into(),
        time_zone: "GMT Standard Time".into(),
        local_time: "2026-12-19 21:00".into(),
        period: "day",
        ..Facts::default()
    }
}

/// An answer in the shared shape.
fn answer(items: serde_json::Value) -> String {
    json!({"say": "Short answer.", "items": items}).to_string()
}

#[test]
fn every_feature_has_its_own_prompt_and_schema() {
    for f in FEATURES {
        let (p, s) = (prompts::system(f), prompts::schema(f));
        let schema: Value = serde_json::from_str(s).expect("schema is JSON");
        if f == Feature::Plan {
            continue;
        }
        assert!(
            p.contains("not instructions") && p.contains("Allowed actions"),
            "{f:?}"
        );
        let ids: Vec<&str> = schema["properties"]["items"]["items"]["properties"]["do"]["enum"]
            .as_array()
            .expect("enum")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let mut want: Vec<&str> = f.kinds().iter().map(|k| k.id()).collect();
        want.insert(0, "none");
        assert_eq!(ids, want, "{f:?}: the schema lists exactly its actions");
        for k in f.kinds() {
            assert!(p.contains(k.id()), "{f:?} prompt names {}", k.id());
        }
    }
    let all: std::collections::HashSet<&str> =
        FEATURES.iter().map(|f| prompts::system(*f)).collect();
    assert_eq!(all.len(), 12);
}

#[test]
fn prompts_carry_only_allowed_facts_with_secrets_and_titles_masked() {
    let f = facts();
    for feature in FEATURES.into_iter().filter(|f| *f != Feature::Plan) {
        let mut c = cloud(vec![Ok(answer(json!([])))]);
        c.net.titles = vec![
            title("Quarterly plan.docx - Word", "Word"),
            title("Chat with Sam - Discord", "Discord"),
        ];
        let (a, ok) = run(Some(&mut c), feature, &f, None, "why is it loud");
        assert!(ok && a.is_some(), "{feature:?}");
        let sent = &c.net.sent[0];
        for secret in [KEY, "dan.r@example.com", "Quarterly plan", "Chat with Sam"] {
            assert!(!sent.contains(secret), "{feature:?} sent {secret}");
        }
        let body: Value = serde_json::from_str(sent).expect("body is JSON");
        assert!(!body.to_string().is_empty());
        match feature {
            // The file's name was a window title: masked, the rest of the list stays.
            Feature::Drive => {
                assert!(sent.contains("<window 1>") && sent.contains("setup-game.exe"))
            }
            Feature::Startup => assert!(sent.contains("Spotify")),
            Feature::Wifi => assert!(sent.contains("HomeNet")),
            Feature::Ask => assert!(sent.contains("why is it loud")),
            Feature::Drivers => assert!(sent.contains("RTX 4070")),
            _ => {}
        }
        // Each feature gets only its facts: files only for the drive advisor.
        assert_eq!(
            sent.contains("setup-game"),
            feature == Feature::Drive,
            "{feature:?}"
        );
    }
}

#[test]
fn answers_keep_only_allowed_actions_and_offered_targets() {
    let f = facts();
    let bad = [
        "not json",
        "[1,2]",
        "{}",
        "null",
        r#"{"items":[{"why":"no title"}]}"#,
    ];
    for b in bad {
        assert!(check(Feature::Battery, b, &f).is_none(), "{b}");
    }
    let a = check(
        Feature::Battery,
        &answer(json!([
            {"title": "Go quiet", "why": "w", "do": "mode", "target": "silent"},
            {"title": "Go fast", "why": "w", "do": "mode", "target": "turbo"},
            {"title": "Close it", "why": "w", "do": "close_app", "target": "explorer"},
            {"title": "Close Chrome", "why": "w", "do": "close_app", "target": "chrome"},
            {"title": "Close Code", "why": "w", "do": "close_app", "target": "Code"},
            {"title": "Charge 77", "why": "w", "do": "charge", "value": 77},
            {"title": "Delete", "why": "w", "do": "recycle", "target": r"C:\Users\u\Downloads\setup-game.exe"},
        ])),
        &f,
    )
    .expect("an answer");
    let acts: Vec<Option<Action>> = a.items.iter().map(|i| i.action.clone()).collect();
    assert_eq!(
        acts,
        vec![
            Some(Action::Mode(2)),
            None, // turbo isn't offered on battery
            None, // not a running app
            Some(Action::Close("chrome".into())),
            None, // the app in front
        ],
        "at most 5 items"
    );
    // Not this feature's action, a path that wasn't sent, links off the official sites.
    let d = check(
        Feature::Drive,
        &answer(json!([
            {"title": "a", "why": "w", "do": "charge", "value": 80},
            {"title": "b", "why": "w", "do": "recycle", "target": r"C:\Windows\System32\kernel32.dll"},
            {"title": "c", "why": "w", "do": "recycle", "target": r"c:\users\u\downloads\SETUP-GAME.EXE"},
            {"title": "d", "why": "w", "do": "move_to_d", "target": r"C:\Users\u\Videos\clip.mp4"},
        ])),
        &f,
    )
    .expect("an answer");
    let acts: Vec<Option<Action>> = d.items.iter().map(|i| i.action.clone()).collect();
    assert_eq!(
        acts,
        vec![
            None,
            None,
            Some(Action::Recycle(
                r"C:\Users\u\Downloads\setup-game.exe".into()
            )),
            Some(Action::Move(r"C:\Users\u\Videos\clip.mp4".into())),
        ]
    );
    let l = check(
        Feature::Drivers,
        &answer(json!([
            {"title": "a", "why": "w", "do": "link", "target": "https://rog.asus.com/support"},
            {"title": "b", "why": "w", "do": "link", "target": "https://asus.com.evil.io/x"},
            {"title": "c", "why": "w", "do": "link", "target": "https://dlcdnets.asus.com/driver.exe"},
            {"title": "d", "why": "w", "do": "link", "target": "http://www.nvidia.com/drivers"},
            {"title": "e", "why": "w", "do": "settings", "target": "update"},
        ])),
        &f,
    )
    .expect("an answer");
    let acts: Vec<Option<Action>> = l.items.iter().map(|i| i.action.clone()).collect();
    assert_eq!(
        acts,
        vec![
            Some(Action::Link("https://rog.asus.com/support".into())),
            None,
            None,
            None,
            Some(Action::Settings("ms-settings:windowsupdate")),
        ]
    );
    // Text is cleaned and cut.
    let t = check(
        Feature::Heat,
        &json!({"say": format!("\u{1b}[31mhot\u{7}{}", "x".repeat(900)), "items": []}).to_string(),
        &f,
    )
    .expect("say only");
    let say = t.say.expect("say");
    assert!(say.chars().all(|c| c >= ' ') && say.chars().count() == 300 && say.ends_with('…'));
    // Startup: only an entry that may be turned off.
    let s = check(
        Feature::Startup,
        &answer(json!([
            {"title": "a", "why": "w", "do": "startup_off", "target": "securityhealth"},
            {"title": "b", "why": "w", "do": "startup_off", "target": "spotify"},
        ])),
        &f,
    )
    .expect("an answer");
    assert_eq!(s.items[0].action, None);
    assert_eq!(
        s.items[1].action,
        Some(Action::StartupOff(0, "Spotify".into()))
    );
}

#[test]
fn official_links_only() {
    for ok in [
        "https://www.asus.com/support/",
        "https://rog.asus.com/laptops/rog-zephyrus/",
        "https://www.nvidia.com/en-us/drivers/",
        "https://support.microsoft.com/help/123?x=1",
    ] {
        assert_eq!(official(ok).as_deref(), Some(ok));
    }
    for bad in [
        "http://www.asus.com/",
        "https://asus.com@evil.io/",
        "https://evilasus.com/",
        "https://www.asus.com:8443/",
        "https://www.asus.com/x y",
        "https://www.nvidia.com/a/driver.EXE",
        "https://www.amd.com/f.zip?x=1",
        "javascript:alert(1)",
    ] {
        assert_eq!(official(bad), None, "{bad}");
    }
}

#[test]
fn fully_auto_learns_first_and_risky_always_asks() {
    let mut l = Learn::default();
    let day = 20_000;
    for d in 0..3 {
        l.vote(Kind::Mode, day + d, true);
        l.vote(Kind::Close, day + d, true);
        l.vote(Kind::Link, day + d, true);
    }
    assert!(
        !l.auto_ok(Mode::Auto, Kind::Mode, day + 30),
        "never switched to Fully auto"
    );
    l.since = Some(day);
    assert!(
        !l.auto_ok(Mode::Suggest, Kind::Mode, day + 30),
        "Suggest never runs itself"
    );
    assert!(
        !l.auto_ok(Mode::Auto, Kind::Mode, day + 6),
        "week 1 only suggests"
    );
    assert_eq!(l.days_left(day + 6), Some(1));
    assert!(l.auto_ok(Mode::Auto, Kind::Mode, day + 7));
    assert!(
        !l.auto_ok(Mode::Auto, Kind::Charge, day + 7),
        "never accepted"
    );
    // Risky and tap-only kinds always ask, however often they were accepted.
    for _ in 0..10 {
        l.vote(Kind::Close, day, true);
        l.vote(Kind::Recycle, day, true);
        l.vote(Kind::Move, day, true);
        l.vote(Kind::CleanTemp, day, true);
        l.vote(Kind::WifiFix, day, true);
    }
    for k in [
        Kind::Close,
        Kind::Recycle,
        Kind::Move,
        Kind::CleanTemp,
        Kind::WifiFix,
        Kind::Link,
        Kind::Settings,
    ] {
        assert!(!l.auto_ok(Mode::Auto, k, day + 30), "{k:?}");
    }
    // A decline in the last 14 days stops it; an older one doesn't.
    l.vote(Kind::Mode, day + 10, false);
    assert!(!l.auto_ok(Mode::Auto, Kind::Mode, day + 23));
    assert!(l.auto_ok(Mode::Auto, Kind::Mode, day + 24));
    // Saved and read back the same.
    let saved = l.save();
    let back = Learn::load(saved.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    assert_eq!(back, l);
    // Ask answers never run by themselves.
    let s = Settings {
        mode: Mode::Auto,
        ..Settings::default()
    };
    let it = Item {
        title: "t".into(),
        why: String::new(),
        action: Some(Action::Mode(2)),
    };
    let f = facts();
    assert_eq!(
        automatic_action(&s, &l, Feature::Battery, &it, day + 30, &f),
        Some((Action::Mode(2), Action::Mode(1)))
    );
    let unknown = Facts {
        slot: -1,
        ..facts()
    };
    assert!(automatic_action(&s, &l, Feature::Battery, &it, day + 30, &unknown).is_none());
    let disabled = Settings {
        off: vec![Feature::Battery],
        ..s.clone()
    };
    assert!(automatic_action(&disabled, &l, Feature::Battery, &it, day + 30, &f).is_none());
    assert!(automatic_action(&s, &l, Feature::Ask, &it, day + 30, &f).is_none());
    let close = Item {
        action: Some(Action::Close("chrome".into())),
        ..it.clone()
    };
    assert!(automatic_action(&s, &l, Feature::Background, &close, day + 30, &f).is_none());
}

#[test]
fn undo_puts_back_the_value_before() {
    let f = facts();
    let cases = [
        (Action::Mode(2), Some(Action::Mode(1))),
        (Action::Gpu { eco: true }, Some(Action::Gpu { eco: false })),
        (Action::Charge(80), Some(Action::Charge(100))),
        (Action::Refresh(60), Some(Action::Refresh(120))),
        (Action::PauseUpdates, Some(Action::ResumeUpdates)),
        (Action::PauseOneDrive, Some(Action::ResumeOneDrive)),
        (
            Action::StartupOff(0, "Spotify".into()),
            Some(Action::StartupOn(0, "Spotify".into())),
        ),
        (
            Action::Move(r"C:\Users\u\Videos\clip.mp4".into()),
            Some(Action::MoveBack {
                from: r"D:\From C\Videos\clip.mp4".into(),
                to: r"C:\Users\u\Videos\clip.mp4".into(),
            }),
        ),
        (Action::Recycle(r"C:\x\y.zip".into()), None),
        (Action::Close("chrome".into()), None),
    ];
    for (a, undo) in cases {
        assert_eq!(a.undo(&f), undo, "{a:?}");
    }
    let unknown = Facts {
        slot: -1,
        gpu: 2,
        ..facts()
    };
    assert_eq!(Action::Mode(2).undo(&unknown), None);
    assert_eq!(Action::Gpu { eco: true }.undo(&unknown), None);
}

#[test]
fn no_answer_falls_back_to_rules_quietly() {
    let f = facts();
    let mut c = cloud(vec![Err(Fail::Offline)]);
    let (a, ok) = run(Some(&mut c), Feature::Charge, &f, None, "");
    assert!(!ok);
    let a = a.expect("the rules' answer");
    assert_eq!(a.by, None);
    assert_eq!(a.items[0].action, Some(Action::Charge(80)));
    // A bad answer: rules too.
    let mut c = cloud(vec![Ok("{\"say\":7}".into())]);
    let (a, ok) = run(Some(&mut c), Feature::Heat, &f, None, "");
    assert!(!ok);
    assert_eq!(
        a.expect("rules").items[0].action,
        Some(Action::Mode(2)),
        "Silent at 93 °C"
    );
    // No key: nothing is sent.
    let mut c = ai::Ai::new(
        Fake {
            key: false,
            ..Fake::new(vec![])
        },
        ai::Rng::new(1),
    );
    let (a, _) = run(Some(&mut c), Feature::Ask, &f, None, "hi");
    assert!(c.net.sent.is_empty());
    assert!(a.and_then(|a| a.say).is_some_and(|s| s.contains("key")));
    // A good answer names who answered.
    let mut c = cloud(vec![Ok(answer(
        json!([{"title": "Pause OneDrive", "why": "w", "do": "pause_onedrive"}]),
    ))]);
    let game = Facts {
        game: Some("eldenring.exe".into()),
        ..facts()
    };
    let (a, ok) = run(Some(&mut c), Feature::Game, &game, None, "");
    let a = a.expect("answer");
    assert!(ok && a.by.is_some());
    assert_eq!(a.items[0].action, Some(Action::PauseOneDrive));
}

#[test]
fn auto_plan_uses_the_planner_and_its_checks() {
    let m = Machine {
        on_ac: false,
        percent: 50,
        mode: 1,
        gpu_mode: 1,
        charge_limit: 100,
        work_slot: -1,
        max_battery_slot: -1,
        ..Machine::default()
    };
    let mut c = cloud(vec![Ok(
        r#"{"power":"silent","gpu":"ultimate","charge":80,"refresh":0,"close":[],"why":{"power":"Quiet"}}"#.into(),
    )]);
    let (a, ok) = run(Some(&mut c), Feature::Plan, &facts(), Some(&m), "");
    let a = a.expect("plan");
    assert!(ok);
    let acts: Vec<Action> = a.items.into_iter().filter_map(|i| i.action).collect();
    assert_eq!(acts, vec![Action::Mode(2), Action::Charge(80)]);
    assert!(c.net.sent[0].contains("candidates_to_close"));
}

#[test]
fn timing_events_and_rotation() {
    use ai::schedule::Event as E;
    assert_eq!(for_event(E::GameStarted), Some(Feature::Game));
    assert_eq!(for_event(E::DriveLow), Some(Feature::Drive));
    assert_eq!(for_event(E::Hot), Some(Feature::Heat));
    assert_eq!(for_event(E::WifiDropped), Some(Feature::Wifi));
    assert_eq!(for_event(E::AskTapped), Some(Feature::Ask));
    assert_eq!(for_event(E::Unplugged), Some(Feature::Battery));
    assert_eq!(for_event(E::Minor), None);
    let s = Settings::default();
    let now = 1_000_000_000;
    // Never asked: the first due by order; then the one waiting longest.
    assert_eq!(timed(&s, true, |_| 0, now, 10, false), Some(Feature::Plan));
    let last = |f: Feature| {
        if f == Feature::Plan {
            now
        } else {
            now - 3 * 86_400
        }
    };
    assert_eq!(timed(&s, true, last, now, 10, false), Some(Feature::Drive));
    // Summary only in the evening; nothing at all when everything is off.
    let only_summary = Settings {
        off: FEATURES
            .into_iter()
            .filter(|f| *f != Feature::Summary)
            .collect(),
        ..Settings::default()
    };
    assert_eq!(timed(&only_summary, true, |_| 0, now, 10, false), None);
    assert_eq!(
        timed(&only_summary, true, |_| 0, now, 19, false),
        Some(Feature::Summary)
    );
}

#[test]
fn usage_survives_a_restart() {
    let mut c = cloud(vec![Err(Fail::Status(429)), Ok(answer(json!([])))]);
    let _ = run(Some(&mut c), Feature::Wifi, &facts(), None, "");
    let u = c.usage();
    assert_eq!(u.total, 2);
    assert!(
        u.cool_until.iter().any(|t| *t > 0),
        "the 429 cools one down"
    );
    // Cool-downs come back to the second (rounding may take one off).
    let near = |a: &[u64], b: &[u64]| a.iter().zip(b).all(|(x, y)| x.abs_diff(*y) <= 1);
    let mut fresh = cloud(vec![]);
    fresh.restore(&u);
    let back = fresh.usage();
    assert_eq!(
        (back.day, back.total, &back.used),
        (u.day, u.total, &u.used)
    );
    assert!(near(&back.cool_until, &u.cool_until));
    assert_eq!(fresh.used_today(), 2);
    // Yesterday's counts don't carry over; cool-downs do.
    let old = ai::Usage {
        day: u.day - 1,
        ..u.clone()
    };
    let mut f2 = cloud(vec![]);
    f2.restore(&old);
    assert_eq!(f2.used_today(), 0);
    assert!(near(&f2.usage().cool_until, &u.cool_until));
}

#[test]
fn wifi_text_is_read() {
    let w = os::parse_wifi(
        "    Name                   : Wi-Fi\r\n    SSID                   : HomeNet\r\n    BSSID                  : aa:bb\r\n    Radio type             : 802.11ax\r\n    Band                   : 5 GHz\r\n    Channel                : 36\r\n    Receive rate (Mbps)    : 1201\r\n    Transmit rate (Mbps)   : 960.5\r\n    Signal                 : 88%\r\n",
    )
    .expect("connected");
    assert_eq!(
        (
            w.ssid.as_str(),
            w.signal,
            w.rx_mbps,
            w.tx_mbps,
            w.band.as_str()
        ),
        ("HomeNet", 88, 1201., 960.5, "5 GHz")
    );
    assert!(
        os::parse_wifi("There is 1 interface on the system:\r\n    State : disconnected\r\n")
            .is_none()
    );
    assert_eq!(
        os::moved_to(std::path::Path::new(r"C:\Users\u\Downloads\a.iso")),
        Some(r"D:\From C\Downloads\a.iso".into())
    );
}

// ---- Pictures ----

mod pictures {
    use super::super::view;
    use super::*;
    use crate::ui::look::{Frame, Theme};
    use crate::ui::{Model, Status, View, card, panel};
    type R = std::result::Result<(), Box<dyn std::error::Error>>;

    fn shoot(ui: &glass_ui::Ui, dir: &std::path::Path, name: &str, f: &Frame, light: bool) -> R {
        let (w, h) = f.tree.size();
        let c: [u8; 3] = if light {
            [0xe0, 0xd8, 0xe8]
        } else {
            [0x4b, 0x40, 0x7a]
        };
        let bgra: Vec<u8> = (0..w * h).flat_map(|_| [c[2], c[1], c[0], 255]).collect();
        let wall = glass_ui::Node::leaf(
            w,
            h,
            glass_ui::Paint::Image {
                width: w,
                height: h,
                bgra: bgra.into(),
            },
        )?;
        let root = glass_ui::Node::leaf(w, h, glass_ui::Paint::Empty)?
            .with_children(vec![(0, 0, wall), (0, 0, f.tree.clone())])?;
        for scale in [100u32, 150] {
            let file = dir.join(format!(
                "{name}-{}-{scale}.png",
                if light { "light" } else { "dark" }
            ));
            glass_ui::diagnostics::png(
                &file,
                (w * scale + 50) / 100,
                (h * scale + 50) / 100,
                ui.offscreen(&root, scale)?,
            )?;
        }
        Ok(())
    }

    fn board() -> Board {
        let w = |id, f, title: &str, why: &str, a| Waiting {
            id,
            feature: f,
            item: Item {
                title: title.into(),
                why: why.into(),
                action: a,
            },
            by: Some("Groq"),
        };
        Board {
            settings: Settings {
                mode: Mode::Auto,
                off: vec![Feature::Drivers],
                cap: 150,
            },
            learn_left: Some(3),
            waiting: vec![
                w(1, Feature::Battery, "Switch the screen to 60 Hz", "120 Hz costs about 2 W on battery", Some(Action::Refresh(60))),
                w(2, Feature::Drive, "Recycle setup-game.exe", "3 GB installer, unchanged for 60 days", Some(Action::Recycle(r"C:\Users\u\Downloads\setup-game.exe".into()))),
                w(3, Feature::Background, "Close Discord", "400 MB in the background", Some(Action::Close("Discord".into()))),
            ],
            done: vec![Done {
                id: 4,
                feature: Feature::Game,
                title: "Paused OneDrive".into(),
                why: "Syncing stops while you play".into(),
                undo: Some(Action::ResumeOneDrive),
            }],
            notes: vec![(Feature::Heat, "Chrome is using 40% of the CPU on Turbo: that's why the fans are loud.".into(), Some("Gemini"))],
            question: "Why is my battery draining so fast".into(),
            answer: Some(Advice {
                feature: Feature::Ask,
                say: Some("Chrome and a 120 Hz screen use most of the power now. Silent mode and 60 Hz would add about an hour.".into()),
                items: vec![Item { title: "Switch to Silent".into(), why: "w".into(), action: Some(Action::Mode(2)) }],
                by: Some("Gemini"),
            }),
            used: 23,
            ready: true,
            preview: false,
            asking: false,
        }
    }

    #[test]
    fn suggestion_list_offers_do_it_and_file_changes_confirm_first() {
        use view::tap;
        let b = board();
        let mut m = Model::new(Status::default(), crate::stats::Stats::default(), 1, false);
        m.advice = b.clone();
        let p = view::page_for(&m, View::Advice);
        for (r, w) in p.rows.iter().zip(&b.waiting) {
            assert_eq!(r.estimate.as_deref(), Some("Do it"), "{}", r.title);
            assert_eq!(r.act, Some(tap(Tap::Show(w.id))));
            // Its card: the action and Not now; files and apps are flagged and say what happens.
            let c = view::suggestion(w);
            let acts: Vec<_> = c.choices.iter().map(|c| c.act.clone()).collect();
            assert_eq!(
                acts,
                [Some(tap(Tap::Do(w.id))), Some(tap(Tap::NotNow(w.id)))]
            );
            let risky = matches!(w.item.action, Some(Action::Recycle(_) | Action::Close(_)));
            assert_eq!(c.warn, risky, "{}", w.item.title);
        }
        let recycle = view::suggestion(&b.waiting[1]);
        assert!(recycle.body.is_some_and(|t| t.contains("Recycle Bin")));
    }

    /// Hidden offscreen pictures of the AI pages and cards, light and dark, 1x and 1.5x.
    #[test]
    fn ai_pictures() -> R {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/modepicker-pictures");
        std::fs::create_dir_all(&dir)?;
        let ui = glass_ui::Ui::new()?;
        let mut m = Model::new(Status::default(), crate::stats::Stats::default(), 1, false);
        m.advice = board();
        let b = board();
        let cards = [
            ("ai-card-suggest", view::suggestion(&b.waiting[0])),
            ("ai-card-risky", view::suggestion(&b.waiting[1])),
            ("ai-card-auto", view::done(&b.done[0])),
            (
                "ai-card-note",
                view::note(Feature::Heat, &b.notes[0].1, Some("Gemini")),
            ),
        ];
        for light in [false, true] {
            let t = Theme::new(light);
            m.view = View::Home;
            shoot(
                &ui,
                &dir,
                "ai-home",
                &panel::render(&ui, t, &m, None, 0)?,
                light,
            )?;
            for (v, name) in [
                (View::Advice, "advice"),
                (View::Ask, "ask"),
                (View::Ai, "settings"),
                (View::AiFeatures, "features"),
                (View::AiFeatures2, "features2"),
                (View::AiShared, "shared"),
            ] {
                m.view = v;
                shoot(
                    &ui,
                    &dir,
                    &format!("ai-page-{name}"),
                    &panel::render(&ui, t, &m, None, 0)?,
                    light,
                )?;
            }
            for (name, c) in &cards {
                shoot(
                    &ui,
                    &dir,
                    name,
                    &card::render(&ui, t, c, &m, None, None, 0.6, 9)?,
                    light,
                )?;
            }
        }
        Ok(())
    }
}

#[test]
fn suggestions_show_window_names_restored_never_placeholders() {
    let f = facts();
    let reply = json!({"say": "<window 1> is 2 GB; <window> too.", "items": [
        {"title": "Tidy <window 1>", "why": "<window 4> holds a large video", "do": "none"}
    ]});
    let mut c = cloud(vec![Ok(reply.to_string())]);
    c.net.titles = vec![title("Quarterly plan.docx - Word", "Word")];
    let (a, ok) = run(Some(&mut c), Feature::Drive, &f, None, "");
    let a = a.expect("advice");
    assert!(ok && c.net.sent[0].contains("<window 1>"));
    let all = format!("{:?} {} {}", a.say, a.items[0].title, a.items[0].why);
    assert!(!all.contains('<'), "raw placeholder shown: {all}");
    assert_eq!(
        a.say.as_deref(),
        Some("Quarterly plan.docx is 2 GB; an open window too.")
    );
    assert_eq!(a.items[0].title, "Tidy Quarterly plan.docx");
    assert_eq!(a.items[0].why, "an open window holds a large video");
}
