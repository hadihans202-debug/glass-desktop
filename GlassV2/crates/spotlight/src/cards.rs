//! Spotlight's QR cards and the colour picker: the words that ask for them, and the colours kept.
//! Pure; the window draws.

/// What "qr ..." asks for.
#[derive(Clone, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum Qr {
    /// "qr" alone.
    Empty,
    /// Join this laptop's own Mobile hotspot.
    Hotspot,
    /// This text, or the full address of a link.
    Text(String),
}
/// "qr github.com", "QR a line of text", "qr hotspot". The text keeps its letters as typed.
pub fn qr(q: &str) -> Option<Qr> {
    let q = q.trim();
    let (word, rest) = q.split_once(char::is_whitespace).unwrap_or((q, ""));
    if !word.eq_ignore_ascii_case("qr") {
        return None;
    }
    let rest = rest.trim();
    Some(match rest.to_lowercase().as_str() {
        "" => Qr::Empty,
        "hotspot" | "my hotspot" | "mobile hotspot" => Qr::Hotspot,
        _ => Qr::Text(crate::as_url(rest).unwrap_or_else(|| rest.into())),
    })
}

/// "color", "pick colour": the words that start the colour picker.
pub fn asks_colour(q: &str) -> bool {
    let q = q.trim().to_lowercase().replace("colour", "color");
    matches!(
        q.as_str(),
        "color" | "pick color" | "pick a color" | "color picker"
    )
}
/// "pin", "pin a window": the words that pin a piece of a window. Whole, so "pin code" is a search.
pub fn asks_pin(q: &str) -> bool {
    let q = q.trim().to_lowercase().replace(" a ", " ");
    matches!(
        q.as_str(),
        "pin" | "pin window" | "pin piece" | "pin piece of window"
    )
}
/// The commands known by more names than the title of their row.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub enum Tool {
    /// The camera mirror under the menu bar.
    Mirror,
    /// The teleprompter's script.
    Prompter,
    /// The lens that reads text on the screen.
    Lens,
    /// A screenshot longer than the screen.
    ScrollShot,
}
/// Whether `q` is one of the tool's names, or one on its way from the second letter on.
pub fn asks_tool(q: &str, tool: Tool) -> bool {
    let q = q.trim().to_lowercase();
    let names: &[&str] = match tool {
        Tool::Mirror => &["camera mirror", "mirror", "camera check", "check camera"],
        Tool::Prompter => &["teleprompter", "prompter"],
        Tool::Lens => &["text lens", "lens", "translate", "translate screen"],
        Tool::ScrollShot => &[
            "scrolling screenshot",
            "scroll screenshot",
            "scroll shot",
            "long screenshot",
            "screenshot",
        ],
    };
    q.len() >= 2 && names.iter().any(|n| n.starts_with(&q))
}
/// 0xRRGGBB as "#RRGGBB".
pub fn hex(rgb: u32) -> String {
    format!("#{:06X}", rgb & 0xffffff)
}
/// How many colours the row keeps.
pub const KEPT: usize = 8;
/// The saved colours, newest first; what is no colour is left out.
pub fn colours(saved: &str) -> Vec<u32> {
    saved
        .split(';')
        .filter(|v| v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        .filter_map(|v| u32::from_str_radix(v, 16).ok())
        .take(KEPT)
        .collect()
}
/// `rgb` as the newest of the kept colours; one that is there already moves to the front.
pub fn keep(kept: &mut Vec<u32>, rgb: u32) {
    kept.retain(|c| *c != rgb);
    kept.insert(0, rgb);
    kept.truncate(KEPT);
}
/// The kept colours as the setting's text: plain hex values.
pub fn saved(kept: &[u32]) -> String {
    let each: Vec<String> = kept.iter().map(|c| format!("{c:06X}")).collect();
    each.join(";")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_words() {
        let text = |t: &str| Some(Qr::Text(t.into()));
        assert_eq!(qr("qr"), Some(Qr::Empty));
        assert_eq!(qr("QR  "), Some(Qr::Empty));
        assert_eq!(qr("qr Hello  World"), text("Hello  World"));
        assert_eq!(
            qr("Qr github.com"),
            text(&crate::as_url("github.com").expect("a link"))
        );
        assert_eq!(qr("qr hotspot"), Some(Qr::Hotspot));
        assert_eq!(qr("qr my Hotspot"), Some(Qr::Hotspot));
        assert_eq!(qr("qr hotspots"), text("hotspots"));
        for q in ["", "qrcode", "scan qr", "hotspot", "qrs x"] {
            assert_eq!(qr(q), None, "{q}");
        }
    }
    #[test]
    fn colour_words() {
        for q in [
            "color",
            "Colour",
            " pick color ",
            "pick a colour",
            "colour picker",
        ] {
            assert!(asks_colour(q), "{q}");
        }
        for q in ["colors", "colo", "color red", "pick", ""] {
            assert!(!asks_colour(q), "{q}");
        }
    }
    #[test]
    fn pin_words() {
        for q in [
            "pin",
            " Pin window ",
            "pin a window",
            "pin a piece",
            "Pin a piece of a window",
        ] {
            assert!(asks_pin(q), "{q}");
        }
        for q in ["", "pi", "pinterest", "pin code", "pins", "spin"] {
            assert!(!asks_pin(q), "{q}");
        }
    }
    #[test]
    fn tool_words() {
        let all = [Tool::Mirror, Tool::Prompter, Tool::Lens, Tool::ScrollShot];
        for (q, tool) in [
            ("camera mirror", Tool::Mirror),
            ("Mirr", Tool::Mirror),
            ("teleprompter", Tool::Prompter),
            ("prompter", Tool::Prompter),
            ("translate", Tool::Lens),
            (" text lens ", Tool::Lens),
            ("lens", Tool::Lens),
            ("Scrolling screenshot", Tool::ScrollShot),
            ("scroll", Tool::ScrollShot),
        ] {
            let found: Vec<Tool> = (all.into_iter()).filter(|t| asks_tool(q, *t)).collect();
            assert_eq!(found, [tool], "{q}");
        }
        for q in ["", "t", "translate hello", "mirrors", "camera app"] {
            assert!(all.iter().all(|t| !asks_tool(q, *t)), "{q}");
        }
    }
    #[test]
    fn hex_has_six_large_digits() {
        assert_eq!(hex(0x00a1ff), "#00A1FF");
        assert_eq!(hex(0), "#000000");
        assert_eq!(hex(0xff12_3456), "#123456");
    }
    #[test]
    fn the_last_eight_colours_newest_first() {
        let mut kept = vec![];
        for c in 1..=9 {
            keep(&mut kept, c);
        }
        assert_eq!(kept, [9, 8, 7, 6, 5, 4, 3, 2]);
        // Picked again: it moves to the front and stands there once.
        keep(&mut kept, 5);
        assert_eq!(kept, [5, 9, 8, 7, 6, 4, 3, 2]);
        assert_eq!(colours(&saved(&kept)), kept);
        assert_eq!(saved(&[0xff, 0xabcdef]), "0000FF;ABCDEF");
        assert_eq!(
            colours("0000ff;;nothex;12345;+12345;00FF00"),
            [0xff, 0xff00]
        );
        assert_eq!(colours(&"000001;".repeat(12)).len(), KEPT);
    }
}
