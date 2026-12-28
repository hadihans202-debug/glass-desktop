//! Optional extra pages from a rows file next to GlassV2.exe (format: specs/friday.md, "Extra
//! settings pages"). No file, no pages. Secret rows live in Windows Credential Manager only.
use crate::catalog::{Ctl, Page, Row, Section};
use crate::store::Store;
use std::path::Path;
use windows::{
    Win32::Security::Credentials::*,
    core::{HSTRING, PWSTR},
};
pub const FILE: &str = "GlassV2Extra.rows";
/// Row ids leave room for 100 rows a page and 50 sections; each page grows the window 32 px.
const MAX_PAGES: usize = 4;
const MAX_ROWS: usize = 100;
const MAX_SECTIONS: usize = 50;
pub fn load() -> Vec<Page> {
    #[cfg(test)]
    return if std::env::var_os("GLASS_DOCK_PROOF_DIR").is_some() {
        // The isolated owner-profile check must not insert the parser test page.
        Vec::new()
    } else {
        parse(TEST_ROWS)
    };
    #[cfg(not(test))]
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(load_from(&exe.parent()?.join(FILE))))
        .unwrap_or_default()
}
pub fn load_from(path: &Path) -> Vec<Page> {
    std::fs::read_to_string(path)
        .map(|text| parse(&text))
        .unwrap_or_default()
}
fn leak(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}
fn key_ok(k: &str) -> bool {
    !k.is_empty()
        && k.len() < 64
        && k.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}
// Extra pages may request a known screen, never a path or command line.
pub fn companion_screen(key: &str) -> Option<&str> {
    match key.strip_prefix("companion_manage_")? {
        verb @ ("history" | "settings" | "memories" | "router" | "voice" | "connections"
        | "chat" | "island") => Some(verb),
        _ => None,
    }
}
#[test]
fn companion_rows_are_fixed_screen_requests() {
    for verb in [
        "history",
        "settings",
        "memories",
        "router",
        "voice",
        "connections",
        "chat",
        "island",
    ] {
        let key = format!("companion_manage_{verb}");
        let r = row(&["companion", &key, "Tools", "", verb]).expect("allowed");
        assert_eq!(r.ctl, Ctl::Button("Open"));
        assert_eq!(companion_screen(r.key), Some(verb));
    }
    for key in [
        "",
        "release_panels",
        "companion_manage_..",
        "companion_manage_voice --extra",
        "companion_manage_unknown",
        "companion_manage_history",
    ] {
        assert!(row(&["companion", key, "Tools", "", "voice"]).is_none());
    }
    assert!(
        row(&[
            "companion",
            "companion_manage_voice",
            "Tools",
            "",
            "voice",
            "extra"
        ])
        .is_none()
    );
}
/// One row line, or None for anything malformed or of an unknown type.
fn row(f: &[&str]) -> Option<Row> {
    let field = |i: usize| f.get(i).copied().unwrap_or("");
    let (kind, key, title, caption) = (field(0), field(1), field(2), field(3));
    if title.is_empty() || (kind != "secret" && !key_ok(key)) {
        return None;
    }
    let ctl = match kind {
        "switch" => Ctl::Switch(field(4) == "1"),
        "choice" => {
            let options: Vec<(&'static str, &'static str)> = field(5)
                .split(';')
                .filter_map(|o| {
                    let (label, value) = o.split_once('=')?;
                    let (label, value) = (label.trim(), value.trim());
                    (!label.is_empty()).then(|| (leak(label), leak(value)))
                })
                .collect();
            // The segmented control has room for seven ids.
            if !(2..=7).contains(&options.len()) {
                return None;
            }
            Ctl::Choice(Box::leak(options.into_boxed_slice()), leak(field(4)))
        }
        "number" => {
            let [def, min, max] = [4, 5, 6].map(|i| field(i).parse::<u32>().ok());
            let (min, max) = (min?, max?);
            if min >= max {
                return None;
            }
            Ctl::Slider {
                min,
                max,
                def: def?.clamp(min, max),
                unit: leak(field(7)),
            }
        }
        "text" => Ctl::Text(leak(field(4))),
        "list" => Ctl::List(leak(
            &field(4)
                .split(';')
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
        )),
        "secret" if !key.is_empty() && key.len() <= 256 && !key.chars().any(char::is_control) => {
            Ctl::Secret
        }
        "companion" if f.len() == 5 && companion_screen(key) == Some(field(4)) => {
            Ctl::Button("Open")
        }
        "info" => Ctl::Info(leak(caption)),
        _ => return None,
    };
    Some(Row {
        key: leak(key),
        title: leak(title),
        caption: if kind == "info" { "" } else { leak(caption) },
        ctl,
    })
}
type Sections = Vec<(&'static str, Vec<Row>)>;
pub fn parse(text: &str) -> Vec<Page> {
    let mut pages: Vec<(Page, Sections)> = vec![];
    // After a rejected page line its rows are dropped, not added to the page before it.
    let mut skipping = false;
    for (n, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let f: Vec<&str> = line.split('|').map(str::trim).collect();
        let hex = |i: usize| f.get(i).and_then(|v| u32::from_str_radix(v, 16).ok());
        match f[0] {
            "page" if f.len() > 1 && !f[1].is_empty() && pages.len() < MAX_PAGES => {
                skipping = false;
                pages.push((
                    Page {
                        name: leak(f[1]),
                        glyph: hex(2).and_then(char::from_u32).unwrap_or('\u{e713}'),
                        color: 0xff000000 | hex(3).unwrap_or(0x8e8e93) & 0xffffff,
                        group: pages.is_empty(),
                        words: "",
                        sections: &[],
                    },
                    vec![],
                ))
            }
            "page" => {
                skipping = true;
                eprintln!("{FILE} line {}: page skipped", n + 1)
            }
            _ if skipping => eprintln!("{FILE} line {}: skipped with its page", n + 1),
            "section" => match pages.last_mut() {
                Some((_, s)) if s.len() < MAX_SECTIONS => {
                    s.push((leak(f.get(1).copied().unwrap_or("")), vec![]))
                }
                _ => eprintln!("{FILE} line {}: section skipped", n + 1),
            },
            _ => {
                let Some((_, sections)) = pages.last_mut() else {
                    eprintln!("{FILE} line {}: no page yet", n + 1);
                    continue;
                };
                let count: usize = sections.iter().map(|s| s.1.len()).sum();
                match row(&f) {
                    Some(r) if count < MAX_ROWS => {
                        if sections.is_empty() {
                            sections.push(("", vec![]));
                        }
                        if let Some(s) = sections.last_mut() {
                            s.1.push(r)
                        }
                    }
                    // The line number only: a line may hold a default someone wants kept private.
                    _ => eprintln!("{FILE} line {}: not a row, skipped", n + 1),
                }
            }
        }
    }
    pages
        .into_iter()
        .map(|(page, sections)| Page {
            sections: Box::leak(
                sections
                    .into_iter()
                    .filter(|(_, rows)| !rows.is_empty())
                    .map(|(header, rows)| Section {
                        header,
                        rows: Box::leak(rows.into_boxed_slice()),
                    })
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            ),
            ..page
        })
        .collect()
}
// ---------------------------------------------------------------- list values
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
/// Standard base64 with padding (what .NET's Convert.ToBase64String writes).
pub fn base64(data: &[u8]) -> String {
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = c
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= c.len() {
                B64[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}
pub fn unbase64(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut acc, mut bits) = (vec![], 0u32, 0);
    for c in s.bytes().take_while(|&c| c != b'=') {
        acc = acc << 6 | B64.iter().position(|&x| x == c)? as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}
/// A list setting's entries: stored as base64 of UTF-8 lines; unreadable or missing = the default.
pub fn entries(s: &Store, key: &str, def: &str) -> Vec<String> {
    let text = s
        .get(key)
        .and_then(unbase64)
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_else(|| def.to_owned());
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}
/// The lines Claude Code needs for "Ask on the island" (glass-sys ai_ask.rs), with this
/// install's own program in them. Shown and copied, never written to a helper's settings.
pub fn ask_lines() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    ask_lines_for(&exe.with_file_name("GlassV2.exe").to_string_lossy())
}
/// Spaces only where a line may break on screen: what is read there is what is copied.
fn ask_lines_for(exe: &str) -> String {
    let exe = exe.replace('\\', r"\\");
    format!(
        r#""PermissionRequest": [{{ "matcher": "Bash|PowerShell", "hooks": [{{ "type": "command", "command": "\"{exe}\" --ai-ask", "timeout": 70 }}] }}]"#
    )
}
#[test]
fn the_hook_lines_name_the_installed_program() {
    assert_eq!(
        ask_lines_for(r"C:\Program Files\Fixture\GlassV2.exe"),
        r#""PermissionRequest": [{ "matcher": "Bash|PowerShell", "hooks": [{ "type": "command", "command": "\"C:\\Program Files\\Fixture\\GlassV2.exe\" --ai-ask", "timeout": 70 }] }]"#
    );
}
// ---------------------------------------------------------------- secrets
/// Whether Credential Manager holds a value for `target`. The value itself is never read out.
pub fn secret_saved(target: &str) -> bool {
    #[cfg(test)]
    if target == glass_sys::spotify::auth::CLIENT_TARGET {
        return false;
    }
    #[cfg(test)]
    if target == "glass-test-saved" {
        return true;
    }
    let mut c = std::ptr::null_mut();
    // SAFETY: the API-owned record is only checked for presence and freed once.
    unsafe {
        if CredReadW(&HSTRING::from(target), CRED_TYPE_GENERIC, None, &mut c).is_err() {
            return false;
        }
        let saved = (*c).CredentialBlobSize > 0;
        CredFree(c.cast());
        saved
    }
}
/// Saves a value (UTF-16, generic, this PC); a blank one removes it.
pub fn save_secret(target: &str, value: &str) -> bool {
    let name: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let value = value.trim();
    if value.is_empty() {
        // SAFETY: a null-terminated name that outlives the call.
        let gone = unsafe {
            CredDeleteW(
                windows::core::PCWSTR(name.as_ptr()),
                CRED_TYPE_GENERIC,
                None,
            )
        };
        return gone.is_ok() || !secret_saved(target);
    }
    let mut blob: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let ok = save_blob(target, &mut blob);
    blob.fill(0);
    ok
}
/// Writes the bytes as they are (generic, this PC). The caller clears them afterwards.
pub fn save_blob(target: &str, blob: &mut [u8]) -> bool {
    let mut name: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let c = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(name.as_mut_ptr()),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: every buffer the record points to outlives the call.
    unsafe { CredWriteW(&c, 0).is_ok() }
}
/// What an edit field starts with: the value, the list's entries joined by "; ", or nothing.
pub fn draft(s: &Store, r: &Row) -> String {
    match r.ctl {
        Ctl::Text(def) => s.get(r.key).filter(|v| !v.is_empty()).unwrap_or(def).into(),
        Ctl::List(def) => entries(s, r.key, def).join("; "),
        _ => String::new(),
    }
}
/// A script the bar can run (glass-sys lyrics_server/script.rs): a file on a drive; or none.
fn script_ok(path: &str) -> bool {
    use std::path::{Component, Prefix};
    let p = Path::new(path);
    path.is_empty()
        || p.is_absolute()
            && matches!(p.components().next(), Some(Component::Prefix(x)) if matches!(x.kind(), Prefix::Disk(_)))
            && p.symlink_metadata().is_ok_and(|m| m.is_file())
            && p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                ["exe", "ps1", "py", "bat", "cmd"]
                    .iter()
                    .any(|k| e.eq_ignore_ascii_case(k))
            })
}
/// Saves a finished edit. Text and lists go to the settings file; a secret only to Credential
/// Manager. Returns false when saving failed.
pub fn commit(s: &mut Store, r: &Row, draft: &str) -> bool {
    match r.ctl {
        Ctl::Secret if r.key == crate::facts::CALENDAR => crate::facts::add_calendars(draft),
        Ctl::Secret if r.key == glass_sys::spotify::auth::CLIENT_TARGET => {
            glass_sys::spotify::auth::set_client_id(draft).is_ok()
        }
        Ctl::Secret => save_secret(r.key, draft),
        _ if crate::extra::draft(s, r) == draft => true,
        Ctl::Text(_) if r.key == "lyrics_script" && !script_ok(draft.trim()) => false,
        // Only what the bar will ask (V1 LyricSources.UrlProblem); empty removes it.
        Ctl::Text(_)
            if r.key == "lyrics_custom_url"
                && !draft.trim().is_empty()
                && !glass_sys::lyrics_server::usable(draft.trim()) =>
        {
            false
        }
        Ctl::Text(_) => {
            s.set(r.key, draft.trim());
            // A new script gets a fresh start: the bar rests a failing one (lyrics_off_script).
            if r.key == "lyrics_script" && !draft.trim().is_empty() {
                s.set("lyrics_off_script", "0");
            }
            // The bar asks this address only with lyrics_network=1: typing it is that consent.
            // An explicit "0" stays.
            if r.key == "lyrics_custom_url"
                && !draft.trim().is_empty()
                && s.get("lyrics_network").is_none()
            {
                s.set("lyrics_network", "1");
            }
            true
        }
        Ctl::List(_) => {
            let lines: Vec<&str> = draft
                .split(';')
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            s.set(r.key, &base64(lines.join("\n").as_bytes()));
            true
        }
        _ => false,
    }
}
#[test]
fn typing_your_lyrics_server_turns_its_network_use_on() -> Result<(), Box<dyn std::error::Error>> {
    let root = crate::fixture_root("lyrics-server")?;
    let mut s = Store::open(&root, None)?;
    let row = crate::catalog::pages()
        .iter()
        .flat_map(|p| p.sections)
        .flat_map(|x| x.rows)
        .find(|r| r.key == "lyrics_custom_url")
        .expect("row");
    assert!(commit(&mut s, row, "https://example.invalid/?t={title}"));
    let asked = bar::lyrics::Options::from_values(&s.values).sources();
    assert!(asked.contains(&"custom"), "{asked:?}");
    assert!(
        crate::store::targets("lyrics_network")[0].1,
        "reaches the bar"
    );
    // An explicit "off" is not overruled.
    s.set("lyrics_network", "0");
    assert!(commit(&mut s, row, "https://example.invalid/?x={title}"));
    assert_eq!(s.get("lyrics_network"), Some("0"));
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
/// The rows every test in this crate sees, as if the file sat next to the exe.
#[cfg(test)]
pub const TEST_ROWS: &str = "\u{feff}# sample
row before any page | x | y
page | Extra sample | e8f2 | 534ab7
switch | sample_on | Sample switch | A caption | 1
section | Choices
choice | sample_pick | Sample choice | | b | A=a; B=b; C=c
choice | sample_one | One option only | | a | A=a
number | sample_n | Sample number | | 3 | 1 | 15 | min
number | sample_bad | Min above max | | 3 | 9 | 2
section | Text
text | sample_text | Sample path | A file | C:\\sample\\file.txt
list | sample_list | Sample list | One per entry | alpha; beta gamma; delta
secret | GlassV2 sample/key | Sample key | Kept in Credential Manager
info | sample_info | Sample note | Read only
unknown | sample_u | Unknown type
switch | Bad Key | Bad key
just junk without bars
section
";
#[cfg(test)]
mod tests {
    use super::*;
    type R = Result<(), Box<dyn std::error::Error>>;
    #[test]
    fn rows_file_parsing() {
        let pages = parse(TEST_ROWS);
        assert_eq!(pages.len(), 1);
        let p = &pages[0];
        assert_eq!(
            (p.name, p.glyph, p.color, p.group),
            ("Extra sample", '\u{e8f2}', 0xff534ab7, true)
        );
        let headers: Vec<_> = p.sections.iter().map(|s| s.header).collect();
        assert_eq!(headers, ["", "Choices", "Text"]);
        let keys: Vec<_> = p
            .sections
            .iter()
            .flat_map(|s| s.rows)
            .map(|r| r.key)
            .collect();
        // Junk, unknown types, bad keys, one-option choices and min >= max are skipped.
        assert_eq!(
            keys,
            [
                "sample_on",
                "sample_pick",
                "sample_n",
                "sample_text",
                "sample_list",
                "GlassV2 sample/key",
                "sample_info"
            ]
        );
        let row = |k: &str| p.sections.iter().flat_map(|s| s.rows).find(|r| r.key == k);
        assert!(matches!(
            row("sample_on").map(|r| &r.ctl),
            Some(Ctl::Switch(true))
        ));
        assert!(
            matches!(row("sample_pick").map(|r| &r.ctl), Some(Ctl::Choice(o, "b")) if o.len() == 3)
        );
        assert!(matches!(
            row("sample_n").map(|r| &r.ctl),
            Some(Ctl::Slider {
                min: 1,
                max: 15,
                def: 3,
                unit: "min"
            })
        ));
        assert!(matches!(
            row("sample_list").map(|r| &r.ctl),
            Some(Ctl::List("alpha\nbeta gamma\ndelta"))
        ));
        // No file: no pages.
        assert!(load_from(Path::new(r"C:\no\such\folder\GlassV2Extra.rows")).is_empty());
        assert!(parse("").is_empty() && parse("switch | a | b").is_empty());
        // The sample page sits before About in the window's own list.
        let all = crate::catalog::pages();
        assert_eq!(all[all.len() - 2].name, "Extra sample");
        assert_eq!(all[all.len() - 1].name, "About");
        assert!(!crate::catalog::soon("sample_on") && crate::catalog::known("sample_on"));
        assert!(!crate::catalog::known("GlassV2 sample/key"));
    }
    /// A short work area caps the window and tightens the sidebar; a tall one keeps the look.
    #[test]
    fn window_fits_a_short_work_area() -> R {
        use crate::view::{H, M, View, frame, side_id};
        let ui = glass_ui::Ui::new_proof()?;
        let root = crate::fixture_root("short-screen")?;
        let s = Store::open(&root, None)?;
        let t = crate::view::Theme::new(&s, 0xc9d6e8);
        let at = |work_h| -> Result<(u32, u32), Box<dyn std::error::Error>> {
            let f = frame(
                &ui,
                t,
                &s,
                &View {
                    work_h,
                    ..Default::default()
                },
                false,
            )?;
            Ok((f.panel_h, f.find(side_id(0)).ok_or("side row")?.r[3]))
        };
        let (free, step) = at(0)?;
        assert_eq!(step, 32);
        assert_eq!(at(free + 2 * M)?, (free, 32));
        assert!(free >= H);
        // A work area 60 px shorter than the window wants (the sidebar outgrows H with 18+ pages).
        let (short, step) = at(free - 60 + 2 * M)?;
        // The sidebar's whole rows set it: within one row step of the work area, never over it.
        assert!(short <= free - 60 && short + 32 > free - 60);
        assert!((26..32).contains(&step));
        // Too short even for 26 px rows: the sidebar is the floor and the frame still builds.
        let (floor, step) = at(400)?;
        assert!(step == 26 && floor > 400 - 2 * M && floor < short);
        drop(s);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
    #[test]
    fn rejected_page_drops_its_rows() {
        let mut text = String::new();
        for i in 1..=4 {
            text += &format!("page | P{i}\nswitch | k{i} | Row {i}\n");
        }
        // A 5th page and a page with no name: their rows go with them.
        text += "page | P5\nswitch | k5 | Row 5\nsection | S5\npage |\nswitch | k6 | Row 6\n";
        let pages = parse(&text);
        assert_eq!(pages.len(), 4);
        let keys: Vec<_> = pages[3]
            .sections
            .iter()
            .flat_map(|s| s.rows)
            .map(|r| r.key)
            .collect();
        assert_eq!(keys, ["k4"]);
        assert_eq!(pages[3].sections.len(), 1);
    }
    #[test]
    fn base64_round_trip() {
        for s in ["", "a", "ab", "abc", "line one\nline two", "Ã¼nÃ¯"] {
            assert_eq!(
                unbase64(&base64(s.as_bytes())).as_deref(),
                Some(s.as_bytes())
            );
        }
        assert_eq!(base64(b"Vertex"), "VmVydGV4");
        assert_eq!(base64(b"ab"), "YWI=");
        assert!(unbase64("not base64!").is_none());
    }
    #[test]
    fn secret_never_reaches_the_settings_file() -> R {
        let target = format!("GlassV2 test/{}", std::process::id());
        let secret = "sk-test-0123456789";
        let r = Row {
            key: leak(&target),
            title: "Test key",
            caption: "",
            ctl: Ctl::Secret,
        };
        let root = crate::fixture_root("secret")?;
        let mut s = Store::open(&root, None)?;
        assert!(!secret_saved(&target));
        assert!(commit(&mut s, &r, secret));
        let saved = secret_saved(&target);
        // Stored as UTF-16 like other readers of these targets expect.
        let mut c = std::ptr::null_mut();
        // SAFETY: read within its size, freed once.
        let blob = unsafe {
            CredReadW(
                &HSTRING::from(target.as_str()),
                CRED_TYPE_GENERIC,
                None,
                &mut c,
            )?;
            let b =
                std::slice::from_raw_parts((*c).CredentialBlob, (*c).CredentialBlobSize as usize)
                    .to_vec();
            CredFree(c.cast());
            b
        };
        assert!(draft(&s, &r).is_empty());
        // A text row in the same store does reach the file.
        let text = Row {
            key: "sample_text",
            title: "t",
            caption: "",
            ctl: Ctl::Text(""),
        };
        assert!(commit(&mut s, &text, "plain value"));
        drop(s);
        let file = std::fs::read_to_string(Store::dir(&root).join(crate::store::FILE))?;
        assert!(commit(&mut Store::open(&root, None)?, &r, ""));
        let gone = !secret_saved(&target);
        let _ = std::fs::remove_dir_all(&root);
        assert!(saved && gone);
        assert_eq!(
            blob,
            secret
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        );
        assert!(file.contains("sample_text=plain value"));
        assert!(!file.contains(secret) && !file.contains(&target));
        Ok(())
    }
    /// The sample page drawn off screen, at rest and mid-edit: every field is a target.
    #[test]
    fn extra_page_layout() -> R {
        use crate::view::{Action, View, frame};
        let ui = glass_ui::Ui::new_proof()?;
        let root = crate::fixture_root("extra-layout")?;
        let s = Store::open(&root, None)?;
        let t = crate::view::Theme::new(&s, 0xc9d6e8);
        let page = crate::catalog::pages()
            .iter()
            .position(|p| p.name == "Extra sample")
            .ok_or("page")?;
        let rest = View {
            page,
            tall: true,
            ..Default::default()
        };
        let f = frame(&ui, t, &s, &rest, false)?;
        let fields: Vec<_> = f
            .hits
            .iter()
            .filter_map(|h| match h.action {
                Action::Edit(r) => Some((h.id, r)),
                _ => None,
            })
            .collect();
        assert_eq!(
            fields.iter().map(|f| f.1.key).collect::<Vec<_>>(),
            ["sample_text", "sample_list", "GlassV2 sample/key"]
        );
        // The list sits below its title across the row; three entries fit one line.
        let list = f.find(fields[1].0).ok_or("list")?;
        assert!(list.r[2] > 400 && list.r[3] == 28);
        let mut tall = 0;
        for (id, row) in &fields {
            let long = "word ".repeat(120);
            let v = View {
                page,
                tall: true,
                edit: Some((*id, *row, long)),
                ..Default::default()
            };
            let f = frame(&ui, t, &s, &v, false)?;
            let hit = f.find(*id).ok_or("field")?;
            tall = tall.max(hit.r[3]);
            let picture = ui.offscreen(&f.tree, 100)?;
            assert!(!picture.is_empty());
            if let Some(dir) = std::env::var_os("GLASS_EXTRA_PNG") {
                let (w, h) = f.tree.size();
                let name = format!("extra-{}.png", row.title.replace(' ', "-"));
                glass_ui::diagnostics::png(&Path::new(&dir).join(name), w, h, picture)?;
            }
        }
        // A long list grows to eight lines while editing; one-line fields stay one line.
        assert_eq!(tall, 10 + 18 * 8);
        drop(s);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
    #[test]
    fn list_commit_stores_base64_lines() -> R {
        let root = crate::fixture_root("list")?;
        let mut s = Store::open(&root, None)?;
        let r = Row {
            key: "sample_list",
            title: "l",
            caption: "",
            ctl: Ctl::List("alpha\nbeta"),
        };
        assert_eq!(draft(&s, &r), "alpha; beta");
        // Unchanged: nothing written.
        assert!(commit(&mut s, &r, "alpha; beta") && s.get("sample_list").is_none());
        assert!(commit(&mut s, &r, " one ;; two words; "));
        assert_eq!(
            s.get("sample_list"),
            Some(base64(b"one\ntwo words").as_str())
        );
        assert_eq!(entries(&s, "sample_list", ""), ["one", "two words"]);
        drop(s);
        let _ = std::fs::remove_dir_all(&root);
        Ok(())
    }
}
#[test]
fn lyrics_inputs_are_validated() -> Result<(), Box<dyn std::error::Error>> {
    let root = crate::fixture_root("lyrics-inputs")?;
    let mut s = Store::open(&root, None)?;
    let row = |k: &str| {
        crate::catalog::pages()
            .iter()
            .flat_map(|p| p.sections)
            .flat_map(|s| s.rows)
            .find(|r| r.key == k)
            .expect("row")
    };
    let script = root.join("lyrics.cmd");
    let text = root.join("lyrics.txt");
    std::fs::write(&script, "")?;
    std::fs::write(&text, "")?;
    let (script, text) = (script.to_string_lossy(), text.to_string_lossy());
    let r = row("lyrics_script");
    for bad in ["lyrics.cmd", r"C:\no\such.cmd", &text] {
        assert!(!commit(&mut s, r, bad), "{bad}");
    }
    assert!(commit(&mut s, r, &script));
    assert!(commit(&mut s, r, ""), "empty removes it");
    assert_eq!(s.get("lyrics_script"), Some(""));
    let r = row("lyrics_custom_url");
    for bad in [
        "http://example.invalid/?t={title}",
        "https://example.invalid/lyrics",
        "https://{title}/?t={title}",
    ] {
        assert!(!commit(&mut s, r, bad), "{bad}");
    }
    assert!(commit(
        &mut s,
        r,
        "https://example.invalid/?t={title}&a={artist}"
    ));
    assert!(commit(&mut s, r, ""));
    drop(s);
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}
