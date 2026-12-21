//! Live library scan: every Steam library and Epic's manifests, parsed by `games`.
//! Unreadable files skip one game, never the scan; nothing here is logged.
use crate::model::Title;
use std::path::{Path, PathBuf};

/// Every `"key" "value"` pair's value for `key` in a Valve KeyValues text.
pub fn vdf_values(text: &str, key: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let (label, rest) = line.trim_start().strip_prefix('"')?.split_once('"')?;
            if !label.eq_ignore_ascii_case(key) {
                return None;
            }
            let rest = rest.trim_start().strip_prefix('"')?;
            let mut out = String::new();
            let mut chars = rest.chars();
            while let Some(c) = chars.next() {
                match c {
                    '"' => return Some(out),
                    '\\' => out.push(chars.next()?),
                    _ => out.push(c),
                }
            }
            None
        })
        .collect()
}
fn libraries(root: &Path) -> Vec<PathBuf> {
    let mut libs = vec![root.to_path_buf()];
    if let Ok(text) = std::fs::read_to_string(root.join("steamapps").join("libraryfolders.vdf")) {
        for p in vdf_values(&text, "path") {
            let p = PathBuf::from(p);
            if !libs
                .iter()
                .any(|l| l.as_os_str().eq_ignore_ascii_case(p.as_os_str()))
            {
                libs.push(p);
            }
        }
    }
    libs
}
/// Steam's own portrait art (V1 `FindSteamCover`): `library_600x900.jpg`, else the newer
/// client's `library_capsule.jpg` (same 600x900 art), each in the app's folder, one of its
/// hashed subfolders, or the old flat `<id>_<name>` layout.
pub fn steam_cover(root: &Path, id: &str) -> Option<String> {
    let cache = root.join("appcache").join("librarycache");
    let dir = cache.join(id);
    let subs: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    ["library_600x900.jpg", "library_capsule.jpg"]
        .into_iter()
        .flat_map(|name| {
            std::iter::once(dir.join(name))
                .chain(subs.iter().map(move |d| d.join(name)))
                .chain(std::iter::once(cache.join(format!("{id}_{name}"))))
        })
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}
/// Last played (unix seconds) and minutes played per app id, from a Steam account's
/// `localconfig.vdf` (V1 `SteamStats`): each `"<digits>"` line opens an app's block.
pub fn steam_stats(text: &str) -> std::collections::HashMap<String, (u64, u32)> {
    let mut stats = std::collections::HashMap::new();
    let mut current: Option<&str> = None;
    for line in text.lines().map(str::trim) {
        if let Some(id) = line
            .strip_prefix('"')
            .and_then(|l| l.strip_suffix('"'))
            .filter(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_digit()))
        {
            current = Some(id);
            continue;
        }
        let Some(id) = current else { continue };
        for (key, last) in [("\"LastPlayed\"", true), ("\"Playtime\"", false)] {
            if let Some(n) = line.strip_prefix(key).and_then(|v| {
                v.trim()
                    .strip_prefix('"')?
                    .strip_suffix('"')?
                    .parse::<u64>()
                    .ok()
            }) {
                let e = stats.entry(id.to_owned()).or_insert((0, 0));
                if last {
                    e.0 = n;
                } else {
                    e.1 = u32::try_from(n).unwrap_or(u32::MAX);
                }
            }
        }
    }
    stats
}
/// The signed-in account's stats: the newest `userdata\<user>\config\localconfig.vdf`.
fn steam_played(root: &Path) -> std::collections::HashMap<String, (u64, u32)> {
    std::fs::read_dir(root.join("userdata"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|u| u.path().join(r"config\localconfig.vdf"))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .max()
        .and_then(|(_, p)| std::fs::read_to_string(p).ok())
        .map(|t| steam_stats(&t))
        .unwrap_or_default()
}
pub fn steam(root: &Path) -> Vec<Title> {
    let mut out = vec![];
    let played = steam_played(root);
    for lib in libraries(root) {
        let apps = lib.join("steamapps");
        let Ok(dir) = std::fs::read_dir(&apps) else {
            continue;
        };
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if !(name.starts_with("appmanifest_") && name.ends_with(".acf")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(e.path()) else {
                continue;
            };
            let Some(game) = games::steam(&text) else {
                continue;
            };
            let mut t = Title::from(game);
            let id = t.key.trim_start_matches("steam:").to_owned();
            t.folder = vdf_values(&text, "installdir")
                .first()
                .map(|d| apps.join("common").join(d).to_string_lossy().into_owned());
            t.cover = steam_cover(root, &id);
            // Steam's own history: "Recent" and "Continue playing" know games not started here.
            if let Some(&(last, minutes)) = played.get(&id) {
                (t.last, t.minutes) = (last, minutes);
            }
            out.push(t);
        }
    }
    out
}
/// One Epic `.item` manifest.
pub fn epic_item(json: &str) -> Option<Title> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let s = |k: &str| v.get(k).and_then(|x| x.as_str());
    let categories: Vec<&str> = v
        .get("AppCategories")?
        .as_array()?
        .iter()
        .filter_map(|c| c.as_str())
        .collect();
    let game = games::epic(games::Epic {
        app: s("AppName")?,
        namespace: s("CatalogNamespace"),
        catalog: s("CatalogItemId"),
        display: s("DisplayName")?,
        categories: &categories,
        exe: s("LaunchExecutable")?,
        install: s("InstallLocation")?,
        incomplete: v
            .get("bIsIncompleteInstall")
            .and_then(|b| b.as_bool())
            .unwrap_or(false),
    })?;
    let mut t = Title::from(game);
    t.set_store_exe(Path::new(s("InstallLocation")?), s("LaunchExecutable")?);
    t.folder = s("InstallLocation").map(str::to_owned);
    Some(t)
}
/// The new Epic launcher's install log (one JSON object a line, the last line per install
/// wins): it writes no `.item` files (V1 L137/L150). Add-on chunks name a parent and are skipped.
pub fn epic_installs(text: &str) -> Vec<Title> {
    let mut last = std::collections::HashMap::new();
    for v in text
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
    {
        if let Some(id) = v.get("installationId").and_then(|x| x.as_str()) {
            last.insert(id.to_owned(), v);
        }
    }
    last.values()
        .filter(|v| v.get("parentInstallationId").is_none())
        .filter_map(|v| {
            let s = |k: &str| v.get(k).and_then(|x| x.as_str());
            let dir = s("dir")?;
            let name = Path::new(dir)
                .file_name()?
                .to_string_lossy()
                .replace(['®', '™'], "");
            let game = games::epic(games::Epic {
                app: s("artifactId")?,
                namespace: s("namespace"),
                catalog: s("itemId"),
                display: name.trim(),
                categories: &["games"],
                exe: s("launchExecutable")?,
                install: dir,
                incomplete: v.get("complete").and_then(|b| b.as_bool()) != Some(true),
            })?;
            let mut t = Title::from(game);
            t.set_store_exe(Path::new(dir), s("launchExecutable")?);
            t.folder = Some(dir.to_owned());
            Some(t)
        })
        .collect()
}
pub fn epic() -> Vec<Title> {
    let base = std::env::var_os("ProgramData")
        .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
    let mut v: Vec<Title> = std::fs::read_dir(base.join(r"Epic\EpicGamesLauncher\Data\Manifests"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.path()
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("item"))
        })
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .filter_map(|j| epic_item(&j))
        .collect();
    if let Some(local) = std::env::var_os("LOCALAPPDATA")
        && let Ok(text) = std::fs::read_to_string(
            Path::new(&local).join(r"com.epicgames.eglv2\installations.jsonl"),
        )
    {
        for t in epic_installs(&text) {
            if !v.iter().any(|o| o.key == t.key) {
                v.push(t)
            }
        }
    }
    v
}
/// Xbox app games (V1 `Xbox()`): `<drive>\XboxGames\<game>\Content\MicrosoftGame.config` names
/// the package; `family` turns its identity into the installed package family, or refuses it.
pub fn xbox(drives: &[PathBuf], family: impl Fn(&str, &str) -> Option<String>) -> Vec<Title> {
    drives
        .iter()
        .flat_map(|d| {
            std::fs::read_dir(d.join("XboxGames"))
                .into_iter()
                .flatten()
                .flatten()
        })
        .filter_map(|e| {
            let dir = e.path();
            let text = std::fs::read_to_string(dir.join(r"Content\MicrosoftGame.config")).ok()?;
            let x = games::xbox(&text)?;
            let fam = family(&x.name, &x.publisher)?;
            let folder = e.file_name().to_string_lossy().into_owned();
            let mut t = Title::from(games::xbox_game(&x, &fam, &folder)?);
            if let Some(exe) = x.executable.as_deref() {
                t.set_store_exe(&dir.join("Content"), exe);
            }
            t.folder = Some(dir.to_string_lossy().into_owned());
            Some(t)
        })
        .collect()
}
/// Steam, Epic, Xbox and loose builds. Games added by hand come from the settings in `model::merge`.
pub fn all(folders: &[String]) -> Vec<Title> {
    let mut v = crate::sys::steam_root()
        .map(|r| steam(Path::new(&r)))
        .unwrap_or_default();
    v.extend(epic());
    v.extend(xbox(&crate::sys::fixed_drives(), crate::sys::xbox_family));
    v.extend(found(
        &crate::sys::game_roots(),
        folders,
        crate::sys::product_name,
    ));
    v
}

// V1 Games.cs Found(): a folder is a game when an engine's files sit in it.
// Unity, Unity IL2CPP, GameMaker, FNA, LOVE, Steamworks.
const ENGINE: [&str; 7] = [
    "unityplayer.dll",
    "gameassembly.dll",
    "data.win",
    "fna.dll",
    "love.dll",
    "steam_api.dll",
    "steam_api64.dll",
];
const SKIP: [&str; 11] = [
    "steamapps",
    "steam",
    "epic games",
    "xboxgames",
    "windowsapps",
    "node_modules",
    "$recycle.bin",
    "system volume information",
    "windows",
    "program files",
    "program files (x86)",
];
/// Installers, uninstallers, crash reporters, redistributables and helpers (V1 `NotTheGame`).
const NOT_THE_GAME: [&str; 12] = [
    "unins",
    "crash",
    "handler",
    "redist",
    "setup",
    "install",
    "dxweb",
    "updater",
    "helper",
    "bugreport",
    "notification",
    "python",
];
fn not_the_game(file: &str) -> bool {
    let f = file.to_lowercase();
    f.starts_with("cef") || NOT_THE_GAME.iter().any(|w| f.contains(w))
}
fn skipped(dir: &Path) -> bool {
    dir.file_name()
        .is_some_and(|n| SKIP.contains(&n.to_string_lossy().to_lowercase().as_str()))
}
/// The plain files in `dir`: lower-case name (for matching), size and path.
fn files(dir: &Path) -> std::io::Result<Vec<(String, u64, PathBuf)>> {
    Ok(std::fs::read_dir(dir)?
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok().filter(|m| m.is_file())?;
            let name = e.file_name().to_string_lossy().to_lowercase();
            Some((name, m.len(), e.path()))
        })
        .collect())
}
/// Unreal (`Engine`), Ren'Py, Godot (`.pck`) and MonoGame, or an engine file above.
pub fn looks_like_game(dir: &Path, files: &[(String, u64, PathBuf)]) -> bool {
    files.iter().any(|(f, ..)| {
        ENGINE.contains(&f.as_str())
            || f.ends_with(".pck")
            || (f.starts_with("monogame") && f.ends_with(".dll"))
    }) || dir.join("Engine").is_dir()
        || dir.join("renpy").is_dir()
}
/// The game's own program: the biggest one that isn't an installer, crash reporter or helper.
fn best_exe(files: &[(String, u64, PathBuf)]) -> Option<&Path> {
    files
        .iter()
        .filter(|(f, ..)| f.ends_with(".exe") && !not_the_game(f))
        .max_by_key(|(_, len, _)| *len)
        .map(|(.., p)| p.as_path())
}
fn engine_name(n: &str) -> bool {
    let n = n.to_lowercase();
    ["unity", "unreal", "godot", "gamemaker", "game maker", "love", "monogame"]
        .iter()
        .any(|w| n.contains(w))
        // ren.?py
        || n.match_indices("ren").any(|(i, _)| {
            let r = &n[i + 3..];
            r.starts_with("py") || r.chars().skip(1).collect::<String>().starts_with("py")
        })
}
fn loose(exe: &Path, dir: &Path, product: fn(&Path) -> Option<String>) -> Title {
    let stem = || {
        exe.file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    // An engine's name is no game's.
    let name = product(exe)
        .filter(|n| !n.trim().is_empty() && !engine_name(n))
        .unwrap_or_else(stem);
    let path = exe.to_string_lossy().into_owned();
    Title {
        key: format!("found:{}", path.replace('|', "%7C")),
        name: name.replace('_', " ").trim().to_owned(),
        location: path,
        folder: Some(dir.to_string_lossy().into_owned()),
        ..Default::default()
    }
}
/// A game folder, or (two levels down: a zip often unpacks into a folder in a folder) the
/// game folders under it. `budget` caps folders looked at, so a huge Downloads can't stall.
fn walk(
    dir: &Path,
    depth: u32,
    out: &mut Vec<Title>,
    budget: &mut u32,
    product: fn(&Path) -> Option<String>,
) {
    if *budget == 0 {
        return;
    }
    *budget -= 1;
    let Ok(list) = files(dir) else { return };
    if looks_like_game(dir, &list)
        && let Some(exe) = best_exe(&list)
    {
        out.push(loose(exe, dir, product));
        return;
    }
    if depth == 0 {
        return;
    }
    let Ok(subs) = std::fs::read_dir(dir) else {
        return;
    };
    for sub in subs
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && !skipped(p))
    {
        walk(&sub, depth - 1, out, budget, product);
    }
}
/// V1 `Found()`: built-in places (itch, Downloads, Desktop, Documents\Games, every fixed drive's
/// \Games) and the owner's `games_folders`. A folder the owner picked may be the game's own;
/// built-in places and whole drives never are, so only their subfolders are looked at.
pub fn found(
    built_in: &[PathBuf],
    mine: &[String],
    product: fn(&Path) -> Option<String>,
) -> Vec<Title> {
    let mut roots: Vec<PathBuf> = built_in.to_vec();
    for m in mine {
        let p = PathBuf::from(m);
        if !roots
            .iter()
            .any(|r| r.as_os_str().eq_ignore_ascii_case(p.as_os_str()))
        {
            roots.push(p);
        }
    }
    let mut out = vec![];
    for root in roots.iter().filter(|r| r.is_dir()) {
        let mut budget = 3000;
        let picked = mine.iter().any(|m| Path::new(m) == root.as_path());
        let own = picked
            && root.parent().is_some()
            && !built_in
                .iter()
                .any(|b| b.as_os_str().eq_ignore_ascii_case(root.as_os_str()));
        if own {
            walk(root, 2, &mut out, &mut budget, product);
        } else if let Ok(subs) = std::fs::read_dir(root) {
            for sub in subs
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir() && !skipped(p))
            {
                walk(&sub, 2, &mut out, &mut budget, product);
            }
        }
    }
    out
}
#[test]
fn loose_builds() {
    let tmp = std::env::temp_dir().join(format!("p7-games-found-{}", std::process::id()));
    let nested = tmp.join(r"Indie Pack 1.2\My_Game");
    let plain = tmp.join("Tools");
    std::fs::create_dir_all(&nested).expect("dir");
    std::fs::create_dir_all(&plain).expect("dir");
    let put = |p: PathBuf, n: usize| std::fs::write(p, vec![0u8; n]).expect("write");
    put(nested.join("UnityPlayer.dll"), 10);
    put(nested.join("My_Game.exe"), 500);
    put(nested.join("UnityCrashHandler64.exe"), 900); // bigger, but not the game
    put(nested.join("unins000.exe"), 900);
    put(nested.join("VC_redist.x64.exe"), 900);
    put(plain.join("Tool.exe"), 500); // a program with no engine files is no game
    let got = found(std::slice::from_ref(&tmp), &[], |_| {
        Some("Unity Player".into())
    });
    let _ = std::fs::remove_dir_all(&tmp);
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].name, "My Game");
    assert!(got[0].location.ends_with(r"My_Game\My_Game.exe"));
    assert!(got[0].key.starts_with("found:") && got[0].watchable() && got[0].takes_options());
    assert!(
        engine_name("Ren'Py") && engine_name("GameMaker Studio") && !engine_name("Hollow Peaks")
    );
}
#[test]
fn manifests() {
    let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Library\"\n\t}\n}";
    assert_eq!(vdf_values(vdf, "path"), [r"D:\Library"]);
    let item = r#"{"AppName":"Fixture","CatalogNamespace":"ns","CatalogItemId":"id","DisplayName":"Demo",
        "AppCategories":["public","games"],"LaunchExecutable":"Bin/demo.exe","InstallLocation":"E:\\Demo","bIsIncompleteInstall":false}"#;
    let t = epic_item(item).expect("epic");
    assert_eq!(
        t.launch_info(),
        ("Epic Games", "demo.exe", r"E:\Demo\Bin\demo.exe")
    );
    assert_eq!(
        (t.key.as_str(), t.folder.as_deref()),
        ("epic:Fixture", Some(r"E:\Demo"))
    );
    assert!(epic_item(&item.replace("false}", "true}")).is_none());
    assert!(epic_item("{").is_none());
    let log = r#"{"version":1,"entries":3}
{"installationId":"A","complete":false,"dir":"C:\\Epic\\Fortnite®","namespace":"fn","itemId":"i","artifactId":"Fortnite","launchExecutable":"Bin/f.exe"}
{"installationId":"B","complete":true,"dir":"C:\\Epic\\Fortnite®","namespace":"fn","itemId":"j","artifactId":"Chunk","parentInstallationId":"A","launchExecutable":""}
{"installationId":"A","complete":true,"dir":"C:\\Epic\\Fortnite®","namespace":"fn","itemId":"i","artifactId":"Fortnite","launchExecutable":"Bin/f.exe"}"#;
    let got = epic_installs(log);
    assert_eq!(got.len(), 1);
    assert_eq!(
        (
            got[0].key.as_str(),
            got[0].name.as_str(),
            got[0].folder.as_deref()
        ),
        ("epic:Fortnite", "Fortnite", Some(r"C:\Epic\Fortnite®"))
    );
    assert!(epic_installs(&log.replace("true", "false")).is_empty());
}
#[test]
fn steam_art_and_history() {
    let root = std::env::temp_dir().join(format!("g1-steam-{}", std::process::id()));
    let cache = root.join(r"appcache\librarycache");
    let put = |p: PathBuf| {
        std::fs::create_dir_all(p.parent().expect("parent")).expect("dir");
        std::fs::write(p, b"jpg").expect("write");
    };
    // The newer client: hashed subfolders, the portrait named library_capsule.jpg.
    put(cache.join(r"7\ab12\library_capsule.jpg"));
    put(cache.join(r"7\cd34\library_hero.jpg"));
    // A 600x900 wins over a capsule; the old flat layout still works.
    put(cache.join(r"8\ef56\library_capsule.jpg"));
    put(cache.join(r"8\library_600x900.jpg"));
    put(cache.join("9_library_600x900.jpg"));
    let got = |id| steam_cover(&root, id).map(|p| p[cache.as_os_str().len()..].to_owned());
    assert_eq!(got("7").as_deref(), Some(r"\7\ab12\library_capsule.jpg"));
    assert_eq!(got("8").as_deref(), Some(r"\8\library_600x900.jpg"));
    assert_eq!(got("9").as_deref(), Some(r"\9_library_600x900.jpg"));
    assert_eq!(got("10"), None);
    let _ = std::fs::remove_dir_all(&root);
    let vdf = "\"apps\"\n{\n\t\"7\"\n\t{\n\t\t\"LastPlayed\"\t\t\"1765000000\"\n\t\t\"Playtime\"\t\t\"95\"\n\t\t\"Playtime2wks\"\t\t\"3\"\n\t}\n\t\"8\"\n\t{\n\t\t\"cloud\"\t\t\"1\"\n\t}\n}";
    let s = steam_stats(vdf);
    assert_eq!(s.get("7"), Some(&(1_765_000_000, 95)));
    assert!(!s.contains_key("8"));
}
#[test]
fn xbox_folders() {
    let root = std::env::temp_dir().join(format!("g1-xbox-{}", std::process::id()));
    let game = root.join(r"XboxGames\Racer\Content");
    std::fs::create_dir_all(&game).expect("dir");
    std::fs::create_dir_all(root.join(r"XboxGames\GameSave")).expect("dir");
    std::fs::write(
        game.join("MicrosoftGame.config"),
        r#"<Game><Identity Name="Studio.Racer" Publisher="CN=Studio"/><ShellVisuals DefaultDisplayName="ms-resource:Name"/></Game>"#,
    )
    .expect("write");
    let installed = |n: &str, _: &str| Some(format!("{n}_hash"));
    let got = xbox(std::slice::from_ref(&root), installed);
    assert_eq!(got.len(), 1);
    assert_eq!(
        (got[0].key.as_str(), got[0].name.as_str()),
        ("xbox:Studio.Racer_hash!Game", "Racer")
    );
    assert!(got[0].watchable() && !got[0].takes_options());
    assert!(xbox(std::slice::from_ref(&root), |_, _| None).is_empty());
    let _ = std::fs::remove_dir_all(&root);
}
/// The owner's real library, read only (`cargo test -p games-window -- --ignored live_library
/// --nocapture`): aggregate counts only. Never print game names or paths.
#[test]
#[ignore]
fn live_library() {
    let _com = glass_sys::status::Worker::new();
    let v = all(&[]);
    let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("local"))
        .join(r"GlassV2\Games\covers");
    let mut available = 0;
    let mut loaded = 0;
    for t in &v {
        let cover = t.cover.clone().or_else(|| {
            let g = games::Game {
                key: t.key.clone(),
                name: t.name.clone(),
                location: String::new(),
                cover: None,
            };
            crate::covers::auto(&g, &dir)
        });
        let decoded = cover
            .as_deref()
            .and_then(|c| crate::sys::decode(Path::new(c), 144, 216, 12.))
            .is_some();
        available += usize::from(cover.is_some());
        loaded += usize::from(decoded);
    }
    println!("library={} covers={available} decoded={loaded}", v.len());
    assert_eq!(loaded, available, "some local artwork did not decode");
}
