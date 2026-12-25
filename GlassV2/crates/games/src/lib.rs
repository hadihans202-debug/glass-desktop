#![forbid(unsafe_code)]
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
pub struct Game {
    pub key: String,
    pub name: String,
    pub location: String,
    pub cover: Option<String>,
}
fn title(name: &str) -> Option<String> {
    let value = name.replace(['®', '™'], "").trim().to_owned();
    (!value.is_empty()).then_some(value)
}
fn field(data: &str, key: &str) -> Option<String> {
    data.lines().find_map(|line| {
        let (label, rest) = line.trim_start().strip_prefix('"')?.split_once('"')?;
        if !label.eq_ignore_ascii_case(key) {
            return None;
        }
        let mut value = String::new();
        let mut chars = rest.trim_start().strip_prefix('"')?.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Some(value),
                '\\' => {
                    let next = chars.next()?;
                    if next != '"' && next != '\\' {
                        value.push('\\')
                    }
                    value.push(next)
                }
                _ => value.push(c),
            }
        }
        None
    })
}
pub fn steam(acf: &str) -> Option<Game> {
    let id = field(acf, "appid")?.parse::<u32>().ok()?;
    let flags = field(acf, "StateFlags")?.parse::<u32>().ok()?;
    if flags & 4 == 0
        || matches!(
            id,
            0 | 228980 | 431960 | 1070560 | 1391110 | 1628350 | 250820 | 1493710
        )
    {
        return None;
    }
    Some(Game {
        key: format!("steam:{id}"),
        name: title(&field(acf, "name")?)?,
        location: format!("steam://rungameid/{id}"),
        cover: None,
    })
}
/// What a Steam manifest says about its download.
#[derive(Debug, PartialEq, Eq)]
pub struct SteamDownload {
    pub id: u32,
    pub name: String,
    pub flags: u32,
    pub done: u64,
    pub total: u64,
}
pub fn steam_download(acf: &str) -> Option<SteamDownload> {
    let id = field(acf, "appid")?.parse().ok()?;
    if matches!(id, 0 | 228980) {
        return None;
    }
    let bytes = |key| field(acf, key).and_then(|v| v.parse().ok()).unwrap_or(0);
    Some(SteamDownload {
        id,
        name: title(&field(acf, "name")?)?,
        flags: field(acf, "StateFlags")?.parse().ok()?,
        done: bytes("BytesDownloaded"),
        total: bytes("BytesToDownload"),
    })
}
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
/// Steam's own folder and every other library it lists.
pub fn libraries(root: &Path) -> Vec<PathBuf> {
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
pub struct Epic<'a> {
    pub app: &'a str,
    pub namespace: Option<&'a str>,
    pub catalog: Option<&'a str>,
    pub display: &'a str,
    pub categories: &'a [&'a str],
    pub exe: &'a str,
    pub install: &'a str,
    pub incomplete: bool,
}
fn valid_app(value: &str) -> bool {
    (1..=100).contains(&value.chars().count())
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || "_.+-".contains(c))
}
pub fn epic(m: Epic<'_>) -> Option<Game> {
    if m.incomplete
        || !m.categories.contains(&"games")
        || !valid_app(m.app)
        || m.install.trim().is_empty()
        || m.exe.trim().is_empty()
        || m.exe.contains(':')
        || m.exe.starts_with(['\\', '/'])
        || m.exe.split(['\\', '/']).any(|p| p == "..")
    {
        return None;
    }
    Some(Game {
        key: format!("epic:{}", m.app),
        name: title(m.display)?,
        location: {
            let id = match (m.namespace, m.catalog) {
                (Some(ns), Some(item)) if !ns.is_empty() && !item.is_empty() => {
                    format!("{}%3A{}%3A{}", escape(ns), escape(item), escape(m.app))
                }
                _ => escape(m.app),
            };
            format!("com.epicgames.launcher://apps/{id}?action=launch&silent=true")
        },
        cover: None,
    })
}
/// What shows that an Epic install is moving. The launcher's own files say only "not complete",
/// which a paused one keeps saying.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EpicSign {
    /// Old launcher: the folder its bytes are staged in. `exe` is there already in an update.
    Staging { folder: PathBuf, exe: PathBuf },
    /// New launcher: the name its log gives to the download that holds the one active slot.
    Slot(String),
}
/// What an Epic launcher's files say about one install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EpicDownload {
    pub id: String,
    pub name: String,
    pub complete: bool,
    /// The version it has (complete) or is going to (not complete), when that is said.
    pub version: Option<String>,
    /// Bytes of the whole install; 0: not said.
    pub total: u64,
    pub sign: EpicSign,
}
/// On a drive letter: a path out of a file must not make Glass open a network share.
fn on_drive(path: &str) -> bool {
    matches!(path.as_bytes(), [d, b':', b'\\' | b'/', ..] if d.is_ascii_alphabetic())
}
/// One `.item` file of the old launcher.
pub fn epic_download(json: &str) -> Option<EpicDownload> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let s = |k: &str| v.get(k)?.as_str().filter(|x| !x.trim().is_empty());
    let install = s("InstallLocation").filter(|p| on_drive(p))?;
    let folder = match s("StagingLocation") {
        Some(p) => on_drive(p).then(|| PathBuf::from(p))?,
        None => Path::new(install).join(r".egstore\bps"),
    };
    let exe = s("LaunchExecutable")?;
    if exe.contains(':') || exe.starts_with(['\\', '/']) {
        return None;
    }
    Some(EpicDownload {
        id: s("AppName").filter(|a| valid_app(a))?.to_owned(),
        name: title(s("DisplayName")?)?,
        complete: !v.get("bIsIncompleteInstall")?.as_bool()?,
        version: None,
        total: v.get("InstallSize").and_then(|n| n.as_u64()).unwrap_or(0),
        sign: EpicSign::Staging {
            folder,
            exe: Path::new(install).join(exe),
        },
    })
}
/// The new launcher's `installations.jsonl`: one JSON object a line, the last line of an install
/// wins. Add-ons (they name a parent) come with their game.
pub fn epic_downloads(text: &str) -> Vec<EpicDownload> {
    let mut last = BTreeMap::new();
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
            let s = |k: &str| v.get(k)?.as_str();
            let id = s("artifactId").filter(|a| valid_app(a))?;
            let complete = v.get("complete")?.as_bool()?;
            Some(EpicDownload {
                id: id.to_owned(),
                name: title(&Path::new(s("dir")?).file_name()?.to_string_lossy())?,
                complete,
                version: s(if complete {
                    "version"
                } else {
                    "pendingVersion"
                })
                .map(str::to_owned),
                total: 0,
                sign: EpicSign::Slot(format!("game:{}:{}:{id}", s("namespace")?, s("itemId")?)),
            })
        })
        .collect()
}
/// One attribute of the first `<tag ...>` in an XML text, entities decoded.
fn attr(xml: &str, tag: &str, name: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = xml
        .match_indices(&open)
        .map(|(i, _)| i + open.len())
        .find(|&i| xml[i..].starts_with(|c: char| c.is_whitespace() || c == '>' || c == '/'))?;
    let body = &xml[start..start + xml[start..].find('>')?];
    let mut rest = body;
    while let Some(i) = rest.find(name) {
        let after = rest[i + name.len()..].trim_start();
        let word_start = i == 0 || rest[..i].ends_with(char::is_whitespace);
        if word_start && let Some(v) = after.strip_prefix('=') {
            let v = v.trim_start();
            let q = v.chars().next().filter(|c| *c == '"' || *c == '\'')?;
            let v = &v[1..];
            return Some(
                v[..v.find(q)?]
                    .replace("&quot;", "\"")
                    .replace("&apos;", "'")
                    .replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&amp;", "&"),
            );
        }
        rest = &rest[i + name.len()..];
    }
    None
}
/// An Xbox app game's `Content\MicrosoftGame.config` (V1 `Xbox()`): its package identity
/// (name, publisher), the app id to start and its display name (`None` when it is a resource).
pub struct Xbox {
    pub name: String,
    pub publisher: String,
    pub app: String,
    pub executable: Option<String>,
    pub display: Option<String>,
}
pub fn xbox(config: &str) -> Option<Xbox> {
    let name = attr(config, "Identity", "Name").filter(|n| valid_app(n))?;
    let publisher = attr(config, "Identity", "Publisher").filter(|p| !p.trim().is_empty())?;
    let app = attr(config, "Executable", "Id")
        .filter(|a| valid_app(a))
        .unwrap_or_else(|| "Game".into());
    let display = attr(config, "ShellVisuals", "DefaultDisplayName")
        .filter(|d| !d.starts_with("ms-resource:"))
        .and_then(|d| title(&d));
    Some(Xbox {
        executable: attr(config, "Executable", "Name"),
        name,
        publisher,
        app,
        display,
    })
}
/// The Xbox game as a library entry: `family` is the package family name Windows derives from
/// the identity, `fallback` names it when the config's name is a resource (its folder's name).
pub fn xbox_game(x: &Xbox, family: &str, fallback: &str) -> Option<Game> {
    if !valid_app(family) {
        return None;
    }
    let aumid = format!("{family}!{}", x.app);
    Some(Game {
        key: format!("xbox:{aumid}"),
        name: x.display.clone().or_else(|| title(fallback))?,
        location: format!("shell:AppsFolder\\{aumid}"),
        cover: None,
    })
}
pub fn manual([path, name, cover]: [&str; 3]) -> Option<Game> {
    if path.trim().is_empty() {
        return None;
    }
    Some(Game {
        key: format!("manual:{}", path.to_lowercase()),
        name: title(name)?,
        location: path.to_owned(),
        cover: (!cover.is_empty()).then(|| cover.to_owned()),
    })
}
pub fn merge(
    games: impl IntoIterator<Item = Game>,
    overrides: &BTreeMap<String, String>,
) -> BTreeMap<String, Game> {
    games
        .into_iter()
        .map(|mut game| {
            if let Some(url) = overrides.get(&game.key) {
                game.cover = Some(url.clone())
            }
            (game.key.clone(), game)
        })
        .collect()
}

fn escape(text: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char)
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
pub enum CoverLookup {
    Local(String),
    Steam(u32),
    Search(String),
    Catalog(u32),
}
const GRID: &str =
    "dimensions=600x900&types=static&nsfw=false&humor=false&mimes=image/png,image/jpeg";
/// Banners ("heroes"), as V1 asked for them.
const HERO: &str =
    "dimensions=1920x620&types=static&nsfw=false&humor=false&mimes=image/png,image/jpeg";
fn normalized_title(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
pub fn catalog_title(title: &str) -> &str {
    match normalized_title(title).as_str() {
        "gta6" | "gtavi" | "grandtheftauto6" | "grandtheftautovi" => "Grand Theft Auto VI",
        _ => title,
    }
}
fn search_id(reply: &str, name: &str) -> Option<u32> {
    if reply.len() > 1_048_576 {
        return None;
    }
    let root = serde_json::from_str::<serde_json::Value>(reply).ok()?;
    if root
        .get("success")
        .is_some_and(|v| v.as_bool() != Some(true))
    {
        return None;
    }
    let wanted = normalized_title(catalog_title(name));
    if wanted.is_empty() {
        return None;
    }
    let mut fallback = None;
    for row in root.get("data")?.as_array()? {
        let Some(id) = row["id"]
            .as_u64()
            .filter(|n| (1..=i32::MAX as u64).contains(n))
        else {
            continue;
        };
        if let Some(title) = row["name"].as_str()
            && normalized_title(catalog_title(title)) == wanted
        {
            return Some(id as u32);
        }
        fallback.get_or_insert(id as u32);
    }
    // A similarly named mod often ranks first, even before the real game.
    if wanted == "grandtheftautovi" {
        None
    } else {
        fallback
    }
}
impl CoverLookup {
    /// Resolve the next request after no usable artwork or a name-search response.
    pub fn next(&self, game: &Game, reply: &str) -> Option<Self> {
        match self {
            Self::Steam(_) => Some(Self::Search(game.name.clone())),
            Self::Search(name) => search_id(reply, name).map(Self::Catalog),
            Self::Catalog(_) | Self::Local(_) => None,
        }
    }
    /// `wide`: banner artwork instead of covers. The name search is the same for both.
    pub fn request(&self, wide: bool) -> Option<String> {
        let (art, query) = if wide {
            ("heroes", HERO)
        } else {
            ("grids", GRID)
        };
        let path = match self {
            Self::Local(_) => return None,
            Self::Steam(id) if *id != 0 => format!("{art}/steam/{id}?{query}"),
            Self::Search(name) if !name.trim().is_empty() => {
                format!("search/autocomplete/{}", escape(catalog_title(name)))
            }
            Self::Catalog(id) if *id != 0 => format!("{art}/game/{id}?{query}"),
            _ => return None,
        };
        Some(format!("https://www.steamgriddb.com/api/v2/{path}"))
    }
}
impl Game {
    /// The caller supplies a resolver for the approved Steam library cache.
    pub fn cover_lookup(&self, mut local: impl FnMut(u32, &str) -> Option<String>) -> CoverLookup {
        if let Some(art) = &self.cover {
            return CoverLookup::Local(art.clone());
        }
        if let Some(id) = self
            .key
            .strip_prefix("steam:")
            .and_then(|id| id.parse().ok())
        {
            for candidate in ["library_600x900.jpg", "library_capsule.jpg"] {
                if let Some(art) = local(id, candidate) {
                    return CoverLookup::Local(art);
                }
            }
            return CoverLookup::Steam(id);
        }
        CoverLookup::Search(self.name.clone())
    }
}
pub fn candidates<'a>(
    options: impl IntoIterator<Item = (u32, u32, &'a str)>,
    size: (u32, u32),
) -> Vec<&'a str> {
    let mut seen = std::collections::HashSet::new();
    options
        .into_iter()
        .filter_map(|(w, h, url)| {
            ((w, h) == size
                && url.starts_with("https://cdn2.steamgriddb.com/")
                && !url.contains(['\r', '\n'])
                && seen.insert(url))
            .then_some(url)
        })
        .collect()
}
#[test]
fn cover_sources() {
    let g = Game {
        key: "steam:12".into(),
        name: "Demo".into(),
        cover: None,
        location: String::new(),
    };
    assert!(
        g.cover_lookup(|_, _| None)
            .request(false)
            .is_some_and(|s| s.contains("/grids/steam/12?"))
    );
    assert!(
        matches!(g.cover_lookup(|_,name|Some(name.into())),CoverLookup::Local(art) if art=="library_600x900.jpg")
    );
    assert!(
        CoverLookup::Search("A B".into())
            .request(false)
            .is_some_and(|s| s.ends_with("/search/autocomplete/A%20B"))
    );
    assert!(
        CoverLookup::Catalog(12)
            .request(false)
            .is_some_and(|s| s.contains("/grids/game/12?"))
    );
    let a = "https://cdn2.steamgriddb.com/a";
    let b = "https://cdn2.steamgriddb.com/b";
    assert_eq!(
        candidates(
            [(600, 900, a), (600, 900, b), (600, 900, a), (1, 1, b)],
            (600, 900)
        ),
        [a, b]
    );
}
#[test]
fn library() {
    assert!(steam("\"appid\" \"0\"").is_none());
    assert!(steam("\"appid\" \"7\"\n\"name\" \"bad").is_none());
    let data = "\"stateflags\" \"4\"\n\"appid\" \"7\"\n\"name\" \"Demo™\"";
    let games = merge(
        [steam(data).expect("fixture"), steam(data).expect("fixture")],
        &BTreeMap::from([("steam:7".into(), "picked".into())]),
    );
    assert_eq!(games.len(), 1);
    assert_eq!(games["steam:7"].cover.as_deref(), Some("picked"));
    assert!(
        epic(Epic {
            app: "x",
            namespace: None,
            catalog: None,
            display: "Demo",
            categories: &["games"],
            exe: "../x",
            install: "fixture",
            incomplete: false
        })
        .is_none()
    );
    assert!(manual(["item", "Demo", ""]).is_some());
    assert!(candidates([(600, 900, "http://example.invalid")], (600, 900)).is_empty());
}

#[test]
fn installed() {
    let data = |id, flags| {
        format!("\"APPID\" \"{id}\"\n\"StateFlags\" \"{flags}\"\n\"NAME\" \"Demo \\\"A\\\"\"")
    };
    assert!(steam(&data(7, 2)).is_none());
    assert!(steam(&data(228980, 4)).is_none());
    assert_eq!(steam(&data(7, 6)).expect("installed").name, "Demo \"A\"");
}

#[test]
fn launcher() {
    let m = Epic {
        app: "A+B",
        namespace: Some("space"),
        catalog: Some("id"),
        display: "Demo",
        categories: &["games"],
        exe: "Bin/test.exe",
        install: "fixture",
        incomplete: false,
    };
    assert_eq!(
        epic(m).expect("epic").location,
        "com.epicgames.launcher://apps/space%3Aid%3AA%2BB?action=launch&silent=true"
    );
}

#[test]
fn lookup_fallback() {
    let game = Game {
        key: "steam:7".into(),
        name: "Sample".into(),
        location: String::new(),
        cover: None,
    };
    let steam = game.cover_lookup(|_, _| None);
    let search = steam.next(&game, "").expect("search");
    assert!(matches!(search,CoverLookup::Search(ref name) if name=="Sample"));
    let catalog = search
        .next(&game, r#"{"success":true,"data":[{"id":9},{"id":1}]}"#)
        .expect("match");
    assert!(matches!(catalog, CoverLookup::Catalog(9)));
    assert!(catalog.next(&game, "").is_none());
    for lookup in [steam, catalog] {
        assert!(
            lookup
                .request(false)
                .expect("grid")
                .ends_with("&types=static&nsfw=false&humor=false&mimes=image/png,image/jpeg")
        );
    }
    for invalid in [
        "",
        "[",
        r#"{"data":[]}"#,
        r#"{"data":[{"id":"9"}]}"#,
        r#"{"data":[{"id":0}]}"#,
    ] {
        assert_eq!(search_id(invalid, "Sample"), None);
    }
}
#[test]
fn app_names() {
    assert!(valid_app("Game_1.a+-"));
    assert!(valid_app(&"a".repeat(100)));
    assert!(!valid_app(&"a".repeat(101)));
    for name in ["", "A B", "a:b", "a/", "a?", "a#b"] {
        assert!(!valid_app(name))
    }
}

#[test]
fn xbox_config() {
    let cfg = r#"<?xml version="1.0"?>
<Game configVersion="1">
  <Identity Name="Studio.Racing" Publisher="CN=A &amp; B, O=Studio" Version="1.0.0.0"/>
  <ExecutableList><Executable Name="racer.exe" Id="Game" TargetDeviceFamily="PC"/></ExecutableList>
  <ShellVisuals DefaultDisplayName="Racing &amp; More™" PublisherDisplayName="Studio"/>
</Game>"#;
    let x = xbox(cfg).expect("config");
    assert_eq!(
        (x.name.as_str(), x.publisher.as_str(), x.app.as_str()),
        ("Studio.Racing", "CN=A & B, O=Studio", "Game")
    );
    let g = xbox_game(&x, "Studio.Racing_8wekyb3d8bbwe", "Folder").expect("game");
    assert_eq!(g.name, "Racing & More");
    assert_eq!(g.key, "xbox:Studio.Racing_8wekyb3d8bbwe!Game");
    assert_eq!(
        g.location,
        r"shell:AppsFolder\Studio.Racing_8wekyb3d8bbwe!Game"
    );
    // A resource name: the folder names it. No identity: not a game we can start.
    let res = cfg.replace("Racing &amp; More™", "ms-resource:Title");
    let x = xbox(&res).expect("config");
    assert_eq!(
        xbox_game(&x, "Studio.Racing_1", "Forza")
            .expect("game")
            .name,
        "Forza"
    );
    assert!(xbox("<Game><Identity Version=\"1\"/></Game>").is_none());
    assert!(xbox_game(&x, "bad family!", "x").is_none());
    // `Name` inside another attribute's name (`PublisherDisplayName`) is not matched.
    assert_eq!(
        attr(r#"<A XName="no" Name="yes"/>"#, "A", "Name").as_deref(),
        Some("yes")
    );
}

#[test]
fn cover_match_rejects_mod_and_prefers_exact_catalog_name() {
    let reply = r#"{"success":true,"data":[{"id":1,"name":"Grand Theft Auto VI mod"},{"id":2,"name":"Grand Theft Auto VI"}]}"#;
    for query in [
        "Grand Theft Auto VI",
        "GTA VI",
        "GTA6",
        "Grand Theft Auto 6",
    ] {
        assert_eq!(search_id(reply, query), Some(2));
        assert_eq!(
            search_id(r#"{"data":[{"id":1,"name":"GTA VI Mod"}]}"#, query),
            None
        );
        assert!(
            CoverLookup::Search(query.into())
                .request(false)
                .is_some_and(|r| r.ends_with("Grand%20Theft%20Auto%20VI"))
        );
    }
    assert_eq!(
        search_id(
            r#"{"data":[{"id":3,"name":"Other"},{"id":4,"name":"Test Game"}]}"#,
            "test-game"
        ),
        Some(4)
    );
}

#[test]
fn hero_requests_and_sizes() {
    let steam = CoverLookup::Steam(12).request(true).unwrap_or_default();
    assert!(
        steam.contains("/heroes/steam/12?dimensions=1920x620&"),
        "{steam}"
    );
    let catalog = CoverLookup::Catalog(12).request(true).unwrap_or_default();
    assert!(
        catalog.contains("/heroes/game/12?dimensions=1920x620&"),
        "{catalog}"
    );
    let a = "https://cdn2.steamgriddb.com/a";
    let b = "https://cdn2.steamgriddb.com/b";
    let rows = [
        (600, 900, a),
        (1920, 620, b),
        (1920, 620, "https://example.invalid/c"),
    ];
    assert_eq!(candidates(rows, (1920, 620)), [b]);
}
#[test]
fn a_manifest_reports_its_download_even_before_the_game_is_installed() {
    // A first download: not installed yet (flag 4 clear), an escaped quote in the name.
    let acf = "\"AppState\"\n{\n\t\"appid\"\t\t\"1091500\"\n\t\"name\"\t\t\"The \\\"X\\\" Game\"\n\t\"StateFlags\"\t\t\"1026\"\n\t\"BytesToDownload\"\t\t\"2000\"\n\t\"BytesDownloaded\"\t\t\"500\"\n}";
    let d = steam_download(acf).expect("download");
    assert_eq!((d.id, d.flags, d.done, d.total), (1091500, 1026, 500, 2000));
    assert_eq!(d.name, "The \"X\" Game");
    // Byte counts are absent until Steam knows them.
    let d = steam_download("\"appid\" \"7\"\n\"StateFlags\" \"4\"\n\"name\" \"Seven\"")
        .expect("installed");
    assert_eq!((d.done, d.total), (0, 0));
    // Steam's own runtimes and a torn file are not downloads to show.
    assert!(
        steam_download("\"appid\" \"228980\"\n\"StateFlags\" \"1024\"\n\"name\" \"Redist\"")
            .is_none()
    );
    assert!(steam_download("\"appid\" \"7\"").is_none());
}
#[test]
fn an_epic_item_reports_its_download() {
    let item = r#"{"AppName":"Seven","DisplayName":"Seven™","InstallLocation":"C:\\G\\Seven","StagingLocation":"D:/Stage","LaunchExecutable":"Bin/s.exe","InstallSize":1000,"bIsIncompleteInstall":true}"#;
    let d = epic_download(item).expect("download");
    assert_eq!((d.id.as_str(), d.name.as_str()), ("Seven", "Seven"));
    assert_eq!((d.complete, d.total), (false, 1000));
    let staging = |folder: &str| EpicSign::Staging {
        folder: folder.into(),
        exe: r"C:\G\Seven\Bin\s.exe".into(),
    };
    assert_eq!(d.sign, staging("D:/Stage"));
    let d = epic_download(&item.replace("D:/Stage", "")).expect("no staging named");
    assert_eq!(d.sign, staging(r"C:\G\Seven\.egstore\bps"));
    assert!(epic_download(&item.replace("true", "false")).is_some_and(|d| d.complete));
    // A network folder, a program outside the install, a torn file and other JSON are refused.
    for bad in [
        item.replace("D:/Stage", r"\\\\host\\share"),
        item.replace(r"C:\\G", r"\\\\host\\G"),
        item.replace("Bin/s.exe", r"\\\\host\\s.exe"),
        item[..60].into(),
        "[1]".into(),
    ] {
        assert!(epic_download(&bad).is_none(), "{bad}");
    }
}
#[test]
fn the_new_epic_launchers_last_line_wins() {
    let line = |complete: bool, pending: &str| {
        format!(
            r#"{{"installationId":"A","complete":{complete},"dir":"C:\\G\\Seven","namespace":"n","itemId":"i","artifactId":"Seven","version":"1"{pending}}}"#
        )
    };
    let busy = line(false, r#","pendingVersion":"2""#);
    let log = format!(
        "{{\"version\":1,\"entries\":2}}\njunk\n{}\n{busy}\n{}",
        line(true, ""),
        r#"{"installationId":"B","complete":false,"dir":"C:\\G\\Seven","namespace":"n","itemId":"j","artifactId":"Add","parentInstallationId":"A"}"#
    );
    let all = epic_downloads(&log);
    assert_eq!(all.len(), 1, "the add-on comes with its game");
    let d = &all[0];
    assert!(!d.complete && d.name == "Seven" && d.id == "Seven");
    assert_eq!((d.version.as_deref(), d.total), (Some("2"), 0));
    assert_eq!(d.sign, EpicSign::Slot("game:n:i:Seven".into()));
    let done = epic_downloads(&line(true, ""));
    assert!(done[0].complete && done[0].version.as_deref() == Some("1"));
}
