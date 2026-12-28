//! The words for this laptop's own switches and sliders: "dark", "brightness 40", "keep awake 1
//! hour". Pure; the window draws the control and sends the command.

/// In the order of `glass_sys::quick::APPEARANCE`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Dark,
    Light,
    Auto,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Awake {
    Hour,
    Always,
    Off,
}
/// What a laptop row is for. An inner None names no state or value: Enter flips the switch, or the
/// slider only shows. Some is what the words ask for ("wifi off").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Appearance(Option<Look>),
    /// The laptop mode's number: 2 Silent, 0 Gaming, 1 Turbo.
    Mode(u8),
    Mute(Option<bool>),
    Volume(Option<u8>),
    Brightness(Option<u8>),
    Night(Option<bool>),
    Saver(Option<bool>),
    Awake(Awake),
    Wifi(Option<bool>),
    Bluetooth(Option<bool>),
}
/// What the words around the name want of it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Want {
    Show,
    On,
    Off,
    To(u8),
}
impl Ask {
    /// This ask with what is wanted of it; None where that makes no sense ("wifi 40").
    fn with(self, want: Want) -> Option<Self> {
        let on = match want {
            Want::Show => return Some(self),
            Want::To(n) => {
                return match self {
                    Self::Volume(_) => Some(Self::Volume(Some(n))),
                    Self::Brightness(_) => Some(Self::Brightness(Some(n))),
                    _ => None,
                };
            }
            Want::On => true,
            Want::Off => false,
        };
        Some(match self {
            Self::Appearance(Some(Look::Dark)) if !on => Self::Appearance(Some(Look::Light)),
            Self::Appearance(Some(Look::Light)) if !on => Self::Appearance(Some(Look::Dark)),
            Self::Appearance(Some(_)) | Self::Mode(_) if on => self,
            Self::Mute(_) => Self::Mute(Some(on)),
            Self::Volume(_) => Self::Mute(Some(!on)),
            Self::Night(_) => Self::Night(Some(on)),
            Self::Saver(_) => Self::Saver(Some(on)),
            Self::Wifi(_) => Self::Wifi(Some(on)),
            Self::Bluetooth(_) => Self::Bluetooth(Some(on)),
            Self::Awake(Awake::Always) if on => self,
            Self::Awake(Awake::Always) => Self::Awake(Awake::Off),
            _ => return None,
        })
    }
}
/// The names that fit from their second letter on, and those that must be typed whole or nearly
/// (their first letters are the start of an app or another command).
const NAMES: [(Ask, &[&str], &[&str]); 15] = [
    (
        Ask::Appearance(Some(Look::Dark)),
        &["dark mode", "dark theme"],
        &[],
    ),
    (
        Ask::Appearance(Some(Look::Light)),
        &["light mode", "light theme"],
        &[],
    ),
    (
        Ask::Appearance(Some(Look::Auto)),
        &[],
        &["auto appearance", "automatic appearance", "auto dark mode"],
    ),
    (Ask::Appearance(None), &[], &["appearance", "theme"]),
    (Ask::Mode(2), &["silent mode"], &[]),
    (
        Ask::Mode(0),
        &["balanced mode"],
        &["gaming", "gaming mode", "performance mode"],
    ),
    (Ask::Mode(1), &["turbo mode"], &[]),
    (Ask::Mute(None), &["mute"], &["mute sound"]),
    (Ask::Mute(Some(false)), &[], &["unmute"]),
    (Ask::Volume(None), &["volume"], &["sound", "sound volume"]),
    (
        Ask::Brightness(None),
        &["brightness"],
        &["screen brightness"],
    ),
    (
        Ask::Night(None),
        &["night light"],
        &["nightlight", "night mode"],
    ),
    (Ask::Saver(None), &["battery saver"], &["energy saver"]),
    (Ask::Wifi(None), &["wifi", "wi-fi"], &["wi fi"]),
    (Ask::Bluetooth(None), &["bluetooth"], &["bt"]),
];
/// The laptop rows for `query`, best first, three at most.
pub fn asks(query: &str) -> Vec<Ask> {
    let q = query.to_lowercase().replace('%', " ");
    let mut words: Vec<&str> = q.split_whitespace().collect();
    let mut want = Want::Show;
    let (lead, cut) = match words[..] {
        ["turn" | "switch", "on", _, ..] => (Want::On, 2),
        ["turn" | "switch", "off", _, ..] => (Want::Off, 2),
        ["turn" | "switch" | "set", _, ..] => (Want::Show, 1),
        ["enable", _, ..] => (Want::On, 1),
        ["disable", _, ..] => (Want::Off, 1),
        ["max" | "full", _, ..] => (Want::To(100), 1),
        _ => (Want::Show, 0),
    };
    words.drain(..cut);
    if let ["keep" | "stay", "awake", rest @ ..] = &words[..]
        && let rest = rest.strip_prefix(&["for"]).unwrap_or(rest)
        && let Some(first) = rest.first()
    {
        // Two lengths exist: any time asked for gets the hour.
        if first.starts_with(|c: char| c.is_ascii_digit()) || matches!(*first, "a" | "an" | "one") {
            return vec![Ask::Awake(Awake::Hour)];
        }
        if matches!(*first, "always" | "forever") {
            return vec![Ask::Awake(Awake::Always)];
        }
    }
    if words.len() > 1 {
        if words.last() == Some(&"percent") {
            words.pop();
        }
        let tail = match words.last().copied().unwrap_or_default() {
            "on" => Some(Want::On),
            "off" => Some(Want::Off),
            "max" => Some(Want::To(100)),
            "min" => Some(Want::To(0)),
            // On or off on its way: the row stays.
            "o" | "of" => Some(Want::Show),
            n if n.bytes().all(|b| b.is_ascii_digit()) => {
                Some(Want::To(n.parse().unwrap_or(100).min(100)))
            }
            _ => None,
        };
        if let Some(tail) = tail {
            want = tail;
            words.pop();
        }
        if words.len() > 1 && matches!(words.last(), Some(&("to" | "at"))) {
            words.pop();
        }
    }
    if want == Want::Show {
        want = lead;
    }
    let name = words.join(" ");
    if matches!(
        name.as_str(),
        "mode" | "modes" | "laptop mode" | "power mode"
    ) {
        return if want == Want::Show {
            vec![Ask::Mode(2), Ask::Mode(0), Ask::Mode(1)]
        } else {
            vec![]
        };
    }
    let fits = |names: &[&str], least| {
        (names.iter()).any(|n| *n == name || (name.len() >= least && n.starts_with(&name)))
    };
    let awake = [Awake::Hour, Awake::Always]
        .map(|a| (Ask::Awake(a), &["keep awake"][..], &["stay awake"][..]));
    (NAMES.into_iter().chain(awake))
        .filter(|(_, short, long)| fits(short, 2) || fits(long, 8))
        .filter_map(|(ask, ..)| ask.with(want))
        .take(3)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_and_what_they_ask() {
        use Ask::*;
        for (q, ask) in [
            ("dark", Appearance(Some(Look::Dark))),
            ("da", Appearance(Some(Look::Dark))),
            ("Dark Mode off", Appearance(Some(Look::Light))),
            ("light mode", Appearance(Some(Look::Light))),
            ("theme", Appearance(None)),
            ("auto appearance", Appearance(Some(Look::Auto))),
            ("silent", Mode(2)),
            ("balanced", Mode(0)),
            ("gaming mode", Mode(0)),
            ("Turbo on", Mode(1)),
            ("mute", Mute(None)),
            ("unmute", Mute(Some(false))),
            ("sound off", Mute(Some(true))),
            ("night light", Night(None)),
            ("turn on night light", Night(Some(true))),
            ("brightness", Brightness(None)),
            ("brightness 40", Brightness(Some(40))),
            ("brightness 40%", Brightness(Some(40))),
            ("Set brightness to 40 %", Brightness(Some(40))),
            ("brightness to", Brightness(None)),
            ("brightness 140", Brightness(Some(100))),
            ("brightness 99999999999", Brightness(Some(100))),
            ("max brightness", Brightness(Some(100))),
            ("vol 30", Volume(Some(30))),
            ("volume max", Volume(Some(100))),
            ("volume min", Volume(Some(0))),
            ("volume 30 percent", Volume(Some(30))),
            ("battery saver", Saver(None)),
            ("wifi", Wifi(None)),
            ("Wi-Fi off", Wifi(Some(false))),
            ("wifi of", Wifi(None)),
            ("turn wifi off", Wifi(Some(false))),
            ("disable bluetooth", Bluetooth(Some(false))),
            ("bt", Bluetooth(None)),
            ("keep awake 1 hour", Awake(super::Awake::Hour)),
            ("keep awake for 2 hours", Awake(super::Awake::Hour)),
            ("keep awake on", Awake(super::Awake::Always)),
            ("keep awake off", Awake(super::Awake::Off)),
        ] {
            assert_eq!(asks(q), [ask], "{q}");
        }
        assert_eq!(asks("mode"), [Mode(2), Mode(0), Mode(1)]);
        assert_eq!(
            asks("keep aw"),
            [Awake(super::Awake::Hour), Awake(super::Awake::Always)]
        );
    }
    #[test]
    fn other_words_get_no_laptop_row() {
        for q in [
            "",
            "d",
            "dark chocolate",
            "muted",
            "brightness -5",
            "brightness off",
            "wifi 40",
            "wifi password",
            "silent off",
            "volume control",
            "games",
            "sleep",
            "on",
            "40",
            "turn on",
            "keep awake until noon",
            "20% of 150",
        ] {
            assert_eq!(asks(q), [], "{q}");
        }
    }
    #[test]
    fn never_more_than_three_rows() {
        for a in 'a'..='z' {
            for b in 'a'..='z' {
                assert!(asks(&format!("{a}{b}")).len() <= 3);
            }
        }
    }
}
