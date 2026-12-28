//! Spotlight rows for commands and lists the window hands in: notes, the focus timer, Windows and
//! Glass Settings pages, open windows and games. Pure: the window runs the `Action`.

/// What Enter on a row does.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum Action {
    /// Append this one-line text to Quick Notes.
    Note(String),
    /// Quiet on and a countdown of this many seconds.
    Focus(u32),
    /// A Windows page: its name and address (`ms-settings:…` or an `.msc` tool).
    Page(&'static str, &'static str),
    /// The page with this name in Glass Settings.
    GlassPage(&'static str),
    /// Switch to the open window at this place in the list given.
    Window(usize),
    /// Play the game at this place in the list given.
    Game(usize),
}
#[cfg_attr(test, derive(Debug))]
pub struct Pick {
    pub title: String,
    pub note: String,
    pub action: Action,
    /// Whole words were typed, not the start of one: a settings page may then be the top hit.
    pub exact: bool,
    /// Only fits if a letter was mistyped.
    pub guess: bool,
}

/// "note ask about question 4"; None without a text. The window saves `Action::Note`.
pub fn note(q: &str) -> Option<Pick> {
    let words: Vec<&str> = q.split_whitespace().collect();
    let first = |i: usize, w: &str| words.get(i).is_some_and(|x| x.eq_ignore_ascii_case(w));
    let at = usize::from(first(0, "add") || first(0, "new"));
    if !first(at, "note") && !first(at, "note:") {
        return None;
    }
    let text = words[at + 1..].join(" ");
    // "note pad" is the app.
    if text.is_empty() || (at == 0 && "pad".eq_ignore_ascii_case(&text)) {
        return None;
    }
    let short: String = text.chars().take(60).collect();
    let more = if short.len() < text.len() { "…" } else { "" };
    Some(Pick {
        title: format!("Add note: {short}{more}"),
        note: "Enter saves it to Quick Notes".into(),
        action: Action::Note(text),
        exact: true,
        guess: false,
    })
}

/// "focus 25", "focus for 1h 30m". `timer` reads "timer 25" as seconds
/// (`glass_sys::live::parse_timer`), so both commands know the same times.
pub fn focus(q: &str, timer: impl Fn(&str) -> Option<u32>) -> Option<Pick> {
    let q = q.trim().to_lowercase();
    let at = q.find(|c: char| !c.is_alphabetic())?;
    let (word, rest) = q.split_at(at);
    if word != "focus" && !typo(word, "focus") {
        return None;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("timer ").unwrap_or(rest);
    let secs = timer(&format!("timer {rest}"))?;
    Some(Pick {
        title: format!("Focus for {}:{:02}", secs / 60, secs % 60),
        note: "Quiet on, counts down in the menu bar".into(),
        action: Action::Focus(secs),
        exact: true,
        guess: false,
    })
}

/// The file name after "convert"; empty for "convert" alone. Ask only when there is no `Answer`.
pub fn convert_file(q: &str) -> Option<String> {
    let mut words = q.split_whitespace();
    words
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("convert"))
        .then(|| words.collect::<Vec<_>>().join(" "))
}

/// Glass Settings pages (names as in settings-window's catalog) where Glass replaced Windows.
const GLASS: [(&str, &str); 18] = [
    ("General", "glass"),
    ("Appearance", "liquid glass"),
    ("Animations", "animation motion"),
    ("Dock", "taskbar"),
    ("Menu Bar", "menubar top bar clock"),
    ("Control Center", "control centre"),
    ("Island and Live Activities", "dynamic island live activity"),
    ("Notifications", "do not disturb dnd banners"),
    ("Focus", "do not disturb dnd quiet"),
    ("Calendar", ""),
    (
        "Desktop and Widgets",
        "desktop widget widgets wallpaper background",
    ),
    ("Spotlight", "search"),
    ("Games", ""),
    ("Keyboard Shortcuts", "hotkeys shortcut shortcuts"),
    ("Hot Corners", "corners"),
    ("Screenshots", "screenshot snip recording"),
    ("Battery and Power", ""),
    ("About", "about glass"),
];
/// Every address is in this Windows' own Settings files (checked 2026-12-23), none was opened.
const PAGES: [(&str, &str, &str); 61] = [
    ("Windows Settings", "ms-settings:", ""),
    (
        "Display",
        "ms-settings:display",
        "brightness resolution screen monitor scale hdr",
    ),
    ("Night light", "ms-settings:nightlight", "warm evening"),
    (
        "Advanced display",
        "ms-settings:display-advanced",
        "refresh rate hz 120",
    ),
    (
        "Graphics",
        "ms-settings:display-advancedgraphics",
        "gpu video card hags",
    ),
    (
        "Sound",
        "ms-settings:sound",
        "volume audio speakers speaker headphones microphone output input",
    ),
    ("App volume", "ms-settings:apps-volume", "mixer sound"),
    (
        "Bluetooth & devices",
        "ms-settings:bluetooth",
        "bt pair headphones earbuds",
    ),
    (
        "Printers & scanners",
        "ms-settings:printers",
        "printer scanner print",
    ),
    ("Mouse", "ms-settings:mousetouchpad", "pointer speed scroll"),
    (
        "Touchpad",
        "ms-settings:devices-touchpad",
        "gestures trackpad",
    ),
    (
        "Typing",
        "ms-settings:typing",
        "keyboard autocorrect spelling",
    ),
    ("USB", "ms-settings:usb", ""),
    ("Wi-Fi", "ms-settings:network-wifi", "wireless"),
    (
        "Network & internet",
        "ms-settings:network",
        "connection dns ip",
    ),
    ("Ethernet", "ms-settings:network-ethernet", "cable lan"),
    ("VPN", "ms-settings:network-vpn", ""),
    ("Proxy", "ms-settings:network-proxy", ""),
    (
        "Mobile hotspot",
        "ms-settings:network-mobilehotspot",
        "share tethering",
    ),
    (
        "Airplane mode",
        "ms-settings:network-airplanemode",
        "flight aeroplane",
    ),
    (
        "Power & battery",
        "ms-settings:powersleep",
        "sleep saver energy screen timeout",
    ),
    (
        "Storage",
        "ms-settings:storagesense",
        "disk space cleanup free drive temporary files",
    ),
    ("Multitasking", "ms-settings:multitasking", "snap alt tab"),
    ("Clipboard", "ms-settings:clipboard", "history copy paste"),
    (
        "Project to this PC",
        "ms-settings:project",
        "cast wireless display",
    ),
    ("Remote Desktop", "ms-settings:remotedesktop", "rdp"),
    (
        "About",
        "ms-settings:about",
        "pc name rename specs specifications ram version",
    ),
    ("Recovery", "ms-settings:recovery", "reset pc go back"),
    ("Troubleshoot", "ms-settings:troubleshoot", "fix problems"),
    (
        "Activation",
        "ms-settings:activation",
        "licence license key",
    ),
    (
        "Installed apps",
        "ms-settings:appsfeatures",
        "uninstall remove programs add",
    ),
    (
        "Default apps",
        "ms-settings:defaultapps",
        "default browser file types",
    ),
    (
        "Startup apps",
        "ms-settings:startupapps",
        "boot start login",
    ),
    (
        "Optional features",
        "ms-settings:optionalfeatures",
        "add feature",
    ),
    (
        "Notifications",
        "ms-settings:notifications",
        "do not disturb banners",
    ),
    (
        "Personalization",
        "ms-settings:personalization",
        "personalisation customise customize",
    ),
    (
        "Background",
        "ms-settings:personalization-background",
        "wallpaper desktop picture",
    ),
    (
        "Colors",
        "ms-settings:colors",
        "colour colours color dark mode light mode accent transparency",
    ),
    ("Themes", "ms-settings:themes", "desktop icons cursor"),
    ("Lock screen", "ms-settings:lockscreen", "screensaver"),
    ("Taskbar", "ms-settings:taskbar", ""),
    ("Fonts", "ms-settings:fonts", ""),
    (
        "Windows Update",
        "ms-settings:windowsupdate",
        "updates upgrade",
    ),
    (
        "Windows Update history",
        "ms-settings:windowsupdate-history",
        "uninstall updates",
    ),
    ("Date & time", "ms-settings:dateandtime", "clock time zone"),
    (
        "Language & region",
        "ms-settings:regionlanguage",
        "keyboard layout country",
    ),
    (
        "Accounts",
        "ms-settings:yourinfo",
        "account profile picture user",
    ),
    (
        "Sign-in options",
        "ms-settings:signinoptions",
        "password pin fingerprint face hello login",
    ),
    ("Other users", "ms-settings:otherusers", "family add user"),
    ("Windows Backup", "ms-settings:backup", "sync onedrive"),
    (
        "Accessibility",
        "ms-settings:easeofaccess",
        "ease of access",
    ),
    (
        "Text size",
        "ms-settings:easeofaccess-display",
        "bigger larger font",
    ),
    (
        "Accessibility keyboard",
        "ms-settings:easeofaccess-keyboard",
        "on screen sticky keys",
    ),
    ("Privacy & security", "ms-settings:privacy", "permissions"),
    (
        "Windows Security",
        "ms-settings:windowsdefender",
        "defender antivirus virus firewall",
    ),
    (
        "Camera privacy",
        "ms-settings:privacy-webcam",
        "webcam camera access",
    ),
    (
        "Microphone privacy",
        "ms-settings:privacy-microphone",
        "mic microphone access",
    ),
    ("Location", "ms-settings:privacy-location", "gps"),
    ("Game Mode", "ms-settings:gaming-gamemode", "gaming"),
    // System tools the app list lacks.
    (
        "Device Manager",
        "devmgmt.msc",
        "devmgmt drivers driver hardware devices",
    ),
    (
        "Disk Management",
        "diskmgmt.msc",
        "diskmgmt partitions partition drives format",
    ),
];

/// The Glass Settings pages `settings` can name.
pub fn glass_pages() -> impl Iterator<Item = &'static str> {
    GLASS.iter().map(|p| p.0)
}
/// Settings pages for the words typed, best first: whole words before the start of one, and there
/// a Glass page before the Windows one it replaced.
pub fn settings(q: &str) -> Vec<Pick> {
    const FILLER: [&str; 12] = [
        "settings", "setting", "open", "change", "turn", "on", "off", "my", "the", "and",
        "windows", "page",
    ];
    let items: Vec<(&str, &str)> = GLASS
        .iter()
        .copied()
        .chain(PAGES.iter().map(|&(name, _, words)| (name, words)))
        .collect();
    let mut hits = rank(q, &items);
    if hits.iter().all(|h| h.level == 0) {
        // "turn on bluetooth", "sound settings": the words that matter.
        let mut typed = words_of(&short(q));
        typed.retain(|w| !FILLER.contains(&w.as_str()));
        let better = rank(&typed.join(" "), &items);
        if !better.is_empty() {
            hits = better;
        }
    }
    // "screen" is the display, not the start of "Screenshots". A Glass page leads by its whole
    // name or its own words: "battery" alone is still the Windows page.
    let joined = words_of(&short(q)).concat();
    let leads = |at: usize| {
        GLASS.get(at).is_some_and(|(name, words)| match *name {
            // "about" alone is this PC's page.
            "About" => joined == "aboutglass",
            _ => {
                words_of(name).concat() == joined
                    || score(q, "", words).is_some_and(|(_, exact)| exact)
            }
        })
    };
    hits.sort_by_key(|h| {
        let place = match h.at < GLASS.len() {
            true if leads(h.at) => 0,
            false => 1,
            true => 2,
        };
        (!h.exact, if h.exact { place } else { 0 })
    });
    hits.into_iter()
        .map(|h| {
            let (action, note) = match h.at.checked_sub(GLASS.len()) {
                None => (Action::GlassPage(GLASS[h.at].0), "Glass Settings"),
                Some(i) => (Action::Page(PAGES[i].0, PAGES[i].1), "Windows Settings"),
            };
            Pick {
                title: items[h.at].0.into(),
                note: note.into(),
                action,
                exact: h.exact,
                guess: h.level == 0,
            }
        })
        .collect()
}

/// Open windows, given as (app name, title), best first; a match in the app's name leads.
pub fn windows(q: &str, open: &[(&str, &str)]) -> Vec<Pick> {
    let mut hits = rank_loose(q, open);
    hits.sort_by_key(|h| score(q, open[h.at].0, "").is_none());
    hits.into_iter()
        .map(|h| {
            let (name, title) = open[h.at];
            Pick {
                title: if title.is_empty() { name } else { title }.into(),
                note: format!("Switch to · {name}"),
                action: Action::Window(h.at),
                exact: h.exact,
                guess: h.level == 0,
            }
        })
        .collect()
}

/// Games by name, best first ("gta" finds Grand Theft Auto).
pub fn games(q: &str, names: &[&str]) -> Vec<Pick> {
    const ROMAN: [&str; 9] = ["ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x"];
    let items: Vec<(&str, &str)> = names.iter().map(|&n| (n, "")).collect();
    let mut hits = rank_loose(q, &items);
    // "gta 5" is Grand Theft Auto V.
    if hits.is_empty()
        && let Some((name, number)) = q.trim().rsplit_once(' ')
        && let Some(i) = (2..=10).position(|n: u8| n.to_string() == number)
    {
        hits = rank_loose(&format!("{name} {}", ROMAN[i]), &items);
    }
    hits.into_iter()
        .map(|h| Pick {
            title: names[h.at].into(),
            note: "Play".into(),
            action: Action::Game(h.at),
            exact: h.exact,
            guess: h.level == 0,
        })
        .collect()
}

struct Hit {
    at: usize,
    level: u8,
    exact: bool,
}
/// The start of the query; nobody types a longer name.
fn short(q: &str) -> String {
    q.trim().chars().take(64).collect()
}
fn rank(q: &str, items: &[(&str, &str)]) -> Vec<Hit> {
    let q = short(q);
    if q.chars().count() < 2 {
        return vec![];
    }
    best(
        items
            .iter()
            .enumerate()
            .filter_map(|(at, (name, words))| {
                score(&q, name, words).map(|(level, exact)| Hit { at, level, exact })
            })
            .collect(),
    )
}
/// `rank`, then the text inside a word too ("craft" finds Minecraft).
fn rank_loose(q: &str, items: &[(&str, &str)]) -> Vec<Hit> {
    let mut hits = rank(q, items);
    let q = short(q).to_lowercase();
    if q.chars().count() >= 2 {
        for (at, (name, words)) in items.iter().enumerate() {
            if (name.to_lowercase().contains(&q) || words.to_lowercase().contains(&q))
                && !hits.iter().any(|h| h.at == at && h.level > 0)
            {
                hits.retain(|h| h.at != at);
                hits.push(Hit {
                    at,
                    level: 1,
                    exact: false,
                });
            }
        }
    }
    best(hits)
}
/// Best first, in the order given within a level; guesses at a typo only when nothing else fits.
fn best(mut hits: Vec<Hit>) -> Vec<Hit> {
    if hits.iter().any(|h| h.level > 0) {
        hits.retain(|h| h.level > 0);
    }
    hits.sort_by_key(|h| (std::cmp::Reverse(h.level), h.at));
    hits
}
fn words_of(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(Into::into)
        .collect()
}
/// How well `q` fits, 0 (a typo) to 6 (the name itself), and whether it is whole words.
fn score(q: &str, name: &str, words: &str) -> Option<(u8, bool)> {
    let typed = words_of(q);
    let (own, extra) = (words_of(name), words_of(words));
    let joined = typed.concat();
    // "c++" and "2+2" leave only single letters: not a name.
    if typed.iter().all(|t| t.chars().count() < 2) {
        return None;
    }
    let exact =
        own.concat() == joined || typed.iter().all(|t| own.contains(t) || extra.contains(t));
    if own.concat() == joined {
        return Some((6, exact));
    }
    // "wifi", "counterstrike": the separators do not count.
    if let Some(i) = (0..own.len()).find(|&i| own[i..].concat().starts_with(&joined)) {
        return Some((if i == 0 { 5 } else { 4 }, exact));
    }
    let initials: String = own.iter().filter_map(|w| w.chars().next()).collect();
    if joined.chars().count() >= 3 && initials.starts_with(&joined) {
        return Some((3, exact));
    }
    // Every word typed must be somewhere; the worst one decides.
    let mut level = 4;
    for t in &typed {
        let starts = |all: &[String]| all.iter().any(|w| w.starts_with(t));
        level = level.min(if own.contains(t) || extra.contains(t) {
            4
        } else if starts(&own) {
            3
        } else if starts(&extra) {
            2
        } else if own.iter().chain(&extra).any(|w| typo(t, w)) {
            0
        } else {
            return None;
        });
    }
    Some((level, exact))
}
/// `typed` is the start of `word` with one slip (two from 8 letters): a letter missing, added,
/// wrong, or two swapped. The first letter must be right, and three letters are too few to guess
/// from ("team" is not "temporary").
fn typo(typed: &str, word: &str) -> bool {
    let a: Vec<char> = typed.chars().collect();
    if a.len() < 4 || a.iter().any(|c| c.is_numeric()) || word.chars().next() != a.first().copied()
    {
        return false;
    }
    let slips = if a.len() >= 8 { 2 } else { 1 };
    let b: Vec<char> = word.chars().take(a.len() + slips).collect();
    let mut rows = vec![(0..=b.len()).collect::<Vec<usize>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let mut n = (rows[i - 1][j] + 1)
                .min(row[j - 1] + 1)
                .min(rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                n = n.min(rows[i - 2][j - 2] + 1);
            }
            row.push(n);
        }
        rows.push(row);
    }
    rows[a.len()].iter().skip(4).any(|&n| n <= slips)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(picks: &[Pick]) -> Vec<&str> {
        picks.iter().map(|p| p.title.as_str()).collect()
    }
    fn top(q: &str) -> Option<Action> {
        settings(q).into_iter().next().map(|p| p.action)
    }
    fn uri(q: &str) -> &'static str {
        match top(q) {
            Some(Action::Page(_, uri)) => uri,
            Some(Action::GlassPage(name)) => name,
            _ => "",
        }
    }

    #[test]
    fn a_note_needs_the_word_and_a_text() {
        let text = |q: &str| match note(q)?.action {
            Action::Note(t) => Some(t),
            _ => None,
        };
        for (q, want) in [
            ("note ask about question 4", "ask about question 4"),
            ("  NOTE Buy Milk ", "Buy Milk"),
            ("note: call Sam", "call Sam"),
            ("add note x", "x"),
            ("New note two\r\nlines", "two lines"),
            ("note سلام 🙂", "سلام 🙂"),
        ] {
            assert_eq!(text(q).as_deref(), Some(want), "{q}");
        }
        for q in [
            "", " ", "note", "note ", "note:", "add note", "add", "notes x", "notepad", "note pad",
        ] {
            assert_eq!(text(q), None, "{q}");
        }
        let long = "é".repeat(100_000);
        let pick = note(&format!("note {long}")).expect("long");
        assert_eq!(pick.title.chars().count(), "Add note: ".len() + 61);
        assert_eq!(pick.action, Action::Note(long));
    }

    #[test]
    fn focus_reads_the_timers_times() {
        let asked = |q: &str| {
            let seen = std::cell::RefCell::new(String::new());
            let pick = focus(q, |t| {
                *seen.borrow_mut() = t.into();
                (t == "timer 25").then_some(1500)
            });
            (pick.map(|p| (p.title, p.action)), seen.into_inner())
        };
        let want = Some(("Focus for 25:00".to_string(), Action::Focus(1500)));
        for q in [
            "focus 25",
            "Focus  25 ",
            "FOCUS 25",
            "focus25",
            "focsu 25",
            "focus timer 25",
        ] {
            assert_eq!(asked(q).0, want, "{q}");
        }
        assert_eq!(asked("focus for 1h 30m").1, "timer for 1h 30m");
        assert_eq!(asked("focus").1, "", "a plain search");
        for q in [
            "",
            "25",
            "focus",
            "focusrite 2",
            "fog 25",
            "folder 25",
            "timer 25",
            "focus x",
        ] {
            assert_eq!(asked(q).0, None, "{q}");
        }
        assert_eq!(asked(&"focus ".repeat(20_000)).0, None);
    }

    #[test]
    fn convert_words() {
        assert_eq!(
            convert_file("Convert  holiday pic").as_deref(),
            Some("holiday pic")
        );
        assert_eq!(convert_file("convert").as_deref(), Some(""));
        for q in ["", "converter", "con"] {
            assert_eq!(convert_file(q), None, "{q}");
        }
    }

    #[test]
    fn settings_pages_for_the_words_people_type() {
        for (q, want) in [
            ("printer", "ms-settings:printers"),
            ("PRINT", "ms-settings:printers"),
            ("pirnter", "ms-settings:printers"),
            ("update", "ms-settings:windowsupdate"),
            ("updaet", "ms-settings:windowsupdate"),
            ("windows update", "ms-settings:windowsupdate"),
            ("wifi", "ms-settings:network-wifi"),
            ("Wi-Fi", "ms-settings:network-wifi"),
            ("wi fi", "ms-settings:network-wifi"),
            ("bt", "ms-settings:bluetooth"),
            ("blue", "ms-settings:bluetooth"),
            ("bluetoth", "ms-settings:bluetooth"),
            ("turn on bluetooth", "ms-settings:bluetooth"),
            ("volume", "ms-settings:sound"),
            ("sound settings", "ms-settings:sound"),
            ("brightness", "ms-settings:display"),
            ("brigthness", "ms-settings:display"),
            ("screen", "ms-settings:display"),
            ("refresh rate", "ms-settings:display-advanced"),
            ("dark mode", "ms-settings:colors"),
            ("vpn", "ms-settings:network-vpn"),
            ("uninstall", "ms-settings:appsfeatures"),
            ("default browser", "ms-settings:defaultapps"),
            ("password", "ms-settings:signinoptions"),
            ("sign in", "ms-settings:signinoptions"),
            ("battery", "ms-settings:powersleep"),
            ("on screen keyboard", "ms-settings:easeofaccess-keyboard"),
            ("acessibilty", "ms-settings:easeofaccess"),
            ("time zone", "ms-settings:dateandtime"),
            ("devmgmt", "devmgmt.msc"),
            ("partitions", "diskmgmt.msc"),
            ("date and time", "ms-settings:dateandtime"),
            ("Privacy and security", "ms-settings:privacy"),
            ("settings", "ms-settings:"),
            ("windows settings", "ms-settings:"),
        ] {
            assert_eq!(uri(q), want, "{q}");
        }
        // Where Glass replaced Windows its page leads, the Windows one stays under it.
        for (q, glass, windows) in [
            ("taskbar", "Dock", "Taskbar"),
            ("wallpaper", "Desktop and Widgets", "Background"),
            ("notifications", "Notifications", "Notifications"),
        ] {
            assert_eq!(top(q), Some(Action::GlassPage(glass)), "{q}");
            assert!(titles(&settings(q)[1..]).contains(&windows), "{q}");
        }
        for q in [
            "", " ", "a", "ate", "&&", "c++", "c#", "zzzz", "studio", "chrome", "team",
        ] {
            assert_eq!(titles(&settings(q)), [""; 0], "{q}");
        }
        let _ = settings(&"wifi ".repeat(20_000));
    }

    /// Every page of Glass Settings by its name, and by the start of it.
    #[test]
    fn glass_pages_by_name() {
        for name in glass_pages().filter(|n| *n != "About") {
            let hit = &settings(name)[0];
            assert!(hit.exact && hit.action == Action::GlassPage(name), "{name}");
        }
        for (q, want) in [
            ("appearance", "Appearance"),
            ("appear", "Appearance"),
            ("menu", "Menu Bar"),
            ("appearance settings", "Appearance"),
            ("glass settings", "General"),
            ("liquid glass", "Appearance"),
            ("shortcuts", "Keyboard Shortcuts"),
            ("widgets", "Desktop and Widgets"),
            ("island", "Island and Live Activities"),
        ] {
            assert_eq!(top(q), Some(Action::GlassPage(want)), "{q}");
        }
        assert!(titles(&settings("battery")).contains(&"Battery and Power"));
        assert!(
            top("about") != Some(Action::GlassPage("About")),
            "this PC's page"
        );
        assert_eq!(top("about glass"), Some(Action::GlassPage("About")));
    }

    #[test]
    fn only_whole_words_make_a_page_the_top_hit() {
        let exact = |q: &str| settings(q)[0].exact;
        for q in ["printer", "update", "wifi", "dark mode"] {
            assert!(exact(q), "{q}");
        }
        for q in ["upd", "blue", "bluetoth"] {
            assert!(!exact(q), "{q}");
            assert_eq!(settings(q)[0].guess, q == "bluetoth", "{q}");
        }
    }

    #[test]
    fn pages_have_names_and_addresses() {
        for (i, (name, uri, _)) in PAGES.iter().enumerate() {
            assert!(!name.is_empty());
            assert!(
                uri.starts_with("ms-settings:") || uri.ends_with(".msc"),
                "{uri}"
            );
            assert!(PAGES[..i].iter().all(|p| p.1 != *uri), "{uri} twice");
            assert!(
                settings(name)
                    .iter()
                    .any(|p| p.exact && p.action == Action::Page(name, uri)),
                "{name}"
            );
        }
    }

    #[test]
    fn open_windows_by_app_then_title() {
        let open = [
            ("Google Chrome", "Discord guide"),
            ("Discord", "#general"),
            ("Word", "Physics essay"),
            ("Explorer", ""),
        ];
        let at =
            |q: &str| -> Vec<Action> { windows(q, &open).into_iter().map(|p| p.action).collect() };
        assert_eq!(at("discord"), [Action::Window(1), Action::Window(0)]);
        assert_eq!(at("disocrd"), [Action::Window(1), Action::Window(0)]);
        assert_eq!(at("ESSAY"), [Action::Window(2)]);
        assert_eq!(at("ssay"), [Action::Window(2)]);
        assert_eq!(at("#gen"), [Action::Window(1)]);
        assert_eq!(at("word physics"), [Action::Window(2)]);
        for q in ["", "w", "#", "nothing here"] {
            assert_eq!(at(q), [], "{q}");
        }
        let pick = &windows("explorer", &open)[0];
        assert_eq!(
            (&*pick.title, &*pick.note),
            ("Explorer", "Switch to · Explorer")
        );
        assert_eq!(windows("essay", &open)[0].title, "Physics essay");
        // A page can set any title.
        let long = "essay ".repeat(20_000);
        assert_eq!(windows("esay", &[("Chrome", &long)]).len(), 1);
        assert!(windows(&"zz ".repeat(20_000), &open).is_empty());
    }

    #[test]
    fn games_by_name_initials_and_typos() {
        let names = [
            "Fortnite",
            "Counter-Strike 2",
            "Grand Theft Auto V",
            "Marvel's Spider-Man",
            "Minecraft",
            "Pokémon",
            "Forza Horizon 5",
        ];
        let found =
            |q: &str| -> Vec<String> { games(q, &names).into_iter().map(|p| p.title).collect() };
        for (q, want) in [
            ("fortnite", "Fortnite"),
            ("fort nite", "Fortnite"),
            ("FORTNTE", "Fortnite"),
            ("counterstrike", "Counter-Strike 2"),
            ("strike", "Counter-Strike 2"),
            ("gta", "Grand Theft Auto V"),
            ("gtav", "Grand Theft Auto V"),
            ("gta v", "Grand Theft Auto V"),
            ("GTA 5", "Grand Theft Auto V"),
            ("grand theft auto 5", "Grand Theft Auto V"),
            ("cs2", "Counter-Strike 2"),
            ("cs 2", "Counter-Strike 2"),
            ("forza 5", "Forza Horizon 5"),
            ("spiderman", "Marvel's Spider-Man"),
            ("craft", "Minecraft"),
            ("mincraft", "Minecraft"),
            ("pokemon", "Pokémon"),
            ("horizon forza", "Forza Horizon 5"),
        ] {
            assert_eq!(found(q), [want], "{q}");
        }
        assert_eq!(found("for"), ["Fortnite", "Forza Horizon 5"]);
        assert_eq!(games("gta", &names)[0].action, Action::Game(2));
        for q in ["", "f", "halo", "🙂", "2+2", "5 5", "gta 6"] {
            assert!(found(q).is_empty(), "{q}");
        }
        assert!(found(&"fortnite".repeat(20_000)).is_empty());
        assert!(games("fortnite", &[]).is_empty());
    }
}
