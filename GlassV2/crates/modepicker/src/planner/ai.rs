//! The Gemini helper for the planner and the System check (V1 `Gemini`). The key lives only in
//! Windows Credential Manager ("ModePicker Gemini", as V1) and only the live transport reads it.
//! Everything sent goes through `scrub::clean` first. Replies are untrusted text.
use super::scrub;
use serde_json::Value;
use std::io::Read;
use std::time::{Duration, Instant};

pub const ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/models/gemini-flash-lite-latest:generateContent";
// A search answer carries grounding metadata as well as the text.
pub(crate) const LIMIT: u64 = 256 * 1024;
const PAUSE: Duration = Duration::from_secs(6 * 3600);

/// What the transport reports instead of a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fail {
    NoKey,
    /// No answer in time or no connection.
    Offline,
    /// Any HTTP status but 200.
    Status(u16),
}

/// The swappable network. `post` is a fixed-origin authenticated POST; what comes back is
/// untrusted text, and nothing is executed here.
pub trait Net {
    type Body: std::io::Read;
    fn post(&mut self, endpoint: &str, json: &str) -> Result<Self::Body, Fail>;
    fn has_key(&self) -> bool;
    fn set_timeout(&mut self, _ms: u32) {}
}

/// Why Gemini gave nothing usable; `Display` is V1's wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    NoKey,
    Paused,
    SearchRefused,
    RateLimit,
    KeyRejected,
    Offline,
    Status(u16),
    Empty,
    Error,
    NoUsableAnswer,
    /// Preview mode never calls Gemini.
    Preview,
}
impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoKey => f.write_str("no key"),
            Self::Paused => f.write_str("paused after a rate limit"),
            Self::SearchRefused => f.write_str("search refused"),
            Self::RateLimit => f.write_str("rate limit (paused 6 hours)"),
            Self::KeyRejected => f.write_str("key rejected"),
            Self::Offline => f.write_str("offline or too slow"),
            Self::Status(c) => write!(f, "error {c}"),
            Self::Empty => f.write_str("empty answer"),
            Self::Error => f.write_str("error"),
            Self::NoUsableAnswer => f.write_str("no usable answer"),
            Self::Preview => f.write_str("preview: Gemini off"),
        }
    }
}

/// A web source from the search tool (plain https links only).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub uri: String,
    pub title: String,
}

pub struct Gemini<T> {
    pub net: T,
    // shortcut: pauses live in memory, so a restart forgets a 429; persist when core's state store lands.
    off_until: Option<Instant>,
    search_off_until: Option<Instant>,
}

impl<T: Net> Gemini<T> {
    pub fn new(net: T) -> Self {
        Self {
            net,
            off_until: None,
            search_off_until: None,
        }
    }
    /// After a 429 Gemini is left alone for 6 hours.
    pub fn paused(&self) -> bool {
        self.off_until.is_some_and(|t| Instant::now() < t)
    }
    /// After a 429 (or refusal) on the search tool, only the search tool is left alone.
    pub fn search_paused(&self) -> bool {
        self.search_off_until.is_some_and(|t| Instant::now() < t)
    }
    /// None when Gemini can be asked, else why not.
    pub fn unavailable(&self) -> Option<Problem> {
        if !self.net.has_key() {
            Some(Problem::NoKey)
        } else {
            self.paused().then_some(Problem::Paused)
        }
    }

    /// The model's text. Blocks up to `timeout_ms`: call it off the UI thread.
    pub fn ask(
        &mut self,
        system: Option<&str>,
        user: &str,
        schema: Option<&str>,
        max_tokens: u32,
        ignore_pause: bool,
        timeout_ms: u32,
    ) -> Result<String, Problem> {
        self.call(
            system,
            user,
            schema,
            max_tokens,
            ignore_pause,
            false,
            timeout_ms,
        )
        .map(|(t, _)| t)
    }

    /// The same with Google Search on. The search tool can't take a response schema, so the
    /// prompt must ask for JSON. `SearchRefused` means only the tool was the trouble.
    pub fn ask_search(
        &mut self,
        system: &str,
        user: &str,
        max_tokens: u32,
        timeout_ms: u32,
    ) -> Result<(String, Vec<Source>), Problem> {
        self.call(
            Some(system),
            user,
            None,
            max_tokens,
            false,
            true,
            timeout_ms,
        )
    }

    /// "Key works" or what went wrong; sends only a one-word test question.
    pub fn test(&mut self) -> String {
        match self.ask(None, "Reply with the single word ok.", None, 8, true, 8000) {
            Ok(_) => "Key works".into(),
            Err(p) => format!("Test failed: {p}"),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn call(
        &mut self,
        system: Option<&str>,
        user: &str,
        schema: Option<&str>,
        max_tokens: u32,
        ignore_pause: bool,
        search: bool,
        timeout_ms: u32,
    ) -> Result<(String, Vec<Source>), Problem> {
        if !self.net.has_key() {
            return Err(Problem::NoKey);
        }
        if self.paused() && !ignore_pause {
            return Err(Problem::Paused);
        }
        if search && self.search_paused() {
            return Err(Problem::SearchRefused);
        }
        let body = request(system, user, schema, max_tokens, search);
        self.net.set_timeout(timeout_ms);
        let reply = match self.net.post(ENDPOINT, &body) {
            Ok(r) => r,
            Err(Fail::NoKey) => return Err(Problem::NoKey),
            Err(f) => {
                let code = match f {
                    Fail::Status(c) => c,
                    _ => 0,
                };
                if search && matches!(code, 429 | 400 | 403) {
                    self.search_off_until = Some(Instant::now() + PAUSE);
                    return Err(Problem::SearchRefused);
                }
                if code == 429 {
                    self.off_until = Some(Instant::now() + PAUSE);
                }
                return Err(match code {
                    429 => Problem::RateLimit,
                    400 | 401 | 403 => Problem::KeyRejected,
                    0 => Problem::Offline,
                    c => Problem::Status(c),
                });
            }
        };
        let mut data = Vec::new();
        reply
            .take(LIMIT + 1)
            .read_to_end(&mut data)
            .map_err(|_| Problem::Error)?;
        if data.len() as u64 > LIMIT {
            return Err(Problem::Error);
        }
        parse_reply(&data).ok_or(Problem::Empty)
    }
}

/// V1's request body, byte for byte (system and user text scrubbed).
fn request(
    system: Option<&str>,
    user: &str,
    schema: Option<&str>,
    max_tokens: u32,
    search: bool,
) -> String {
    let q = |s: &str| Value::String(scrub::clean(s)).to_string();
    let gen_cfg = match schema {
        Some(s) => format!(
            "\"maxOutputTokens\":{max_tokens},\"temperature\":0.2,\"responseMimeType\":\"application/json\",\"responseSchema\":{s}"
        ),
        None => format!("\"maxOutputTokens\":{max_tokens}"),
    };
    let head = system.map_or("{".into(), |s| {
        format!(
            "{{\"systemInstruction\":{{\"parts\":[{{\"text\":{}}}]}},",
            q(s)
        )
    });
    let tools = if search {
        ",\"tools\":[{\"google_search\":{}}]"
    } else {
        ""
    };
    format!(
        "{head}\"contents\":[{{\"role\":\"user\",\"parts\":[{{\"text\":{}}}]}}],\"generationConfig\":{{{gen_cfg}}}{tools}}}",
        q(user)
    )
}

/// The answer text and the search tool's sources; None when there is no text.
fn parse_reply(data: &[u8]) -> Option<(String, Vec<Source>)> {
    let root: Value = serde_json::from_slice(data).ok()?;
    let c0 = &root["candidates"][0];
    let text: String = c0["content"]["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["text"].as_str())
        .collect();
    let mut sources: Vec<Source> = Vec::new();
    for chunk in c0["groundingMetadata"]["groundingChunks"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let (Some(uri), title) = (chunk["web"]["uri"].as_str(), chunk["web"]["title"].as_str())
        else {
            continue;
        };
        // Only plain https links are ever shown or opened.
        let plain = uri
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
            && !uri.contains([' ', '"', '\'', '<', '>', '\\']);
        if plain && !sources.iter().any(|s| s.uri == uri) {
            sources.push(Source {
                uri: uri.into(),
                title: title.unwrap_or("").trim().into(),
            });
        }
    }
    (!text.is_empty()).then_some((text, sources))
}

/// Free text from Gemini: control characters out, trimmed, cut to `max` (with …); None if empty.
pub fn clean_text(v: &Value, max: usize) -> Option<String> {
    let s: String = v
        .as_str()?
        .chars()
        .filter(|&c| c >= ' ' && c != '\u{7f}')
        .collect();
    let s = s.trim();
    if s.is_empty() {
        None
    } else if s.chars().count() > max {
        Some(s.chars().take(max - 1).chain(['…']).collect())
    } else {
        Some(s.into())
    }
}

/// `clean_text` for a sentence a person reads: a model sometimes copies the facts' field names
/// into it. "(can_turn_off true)" goes, a bare "charge_limit" becomes "charge limit".
pub fn plain_text(v: &Value, max: usize) -> Option<String> {
    const ENDS: [char; 14] = [
        ' ', '(', ')', '[', ']', '"', '\'', '`', '.', ',', ';', ':', '=', '?',
    ];
    // Not a path's or a file's name: those keep a slash or a dot inside.
    let field = |w: &str| {
        let w = w.trim_matches(ENDS);
        w.contains('_') && w.chars().all(|c| c.is_ascii_lowercase() || c == '_')
    };
    let mut rest = v.as_str()?;
    let mut s = String::new();
    while let Some((head, after)) = rest.split_once(')') {
        match head.rsplit_once('(') {
            // A yes or no says nothing without its name; a number stays.
            Some((before, inside))
                if inside.split([' ', ':', '=']).any(field)
                    && (inside.contains("true") || inside.contains("false")) =>
            {
                s.push_str(before.trim_end())
            }
            _ => {
                s.push_str(head);
                s.push(')');
            }
        }
        rest = after;
    }
    s.push_str(rest);
    let words: String = s
        .split_inclusive([' ', ':', '='])
        .map(|w| {
            if field(w) {
                w.replace('_', " ")
            } else {
                w.into()
            }
        })
        .collect();
    clean_text(&Value::from(words), max)
}
#[test]
fn a_sentence_carries_no_field_names() {
    for (raw, want) in [
        (
            "Teams is set to start with Windows (can_turn_off true).",
            "Teams is set to start with Windows.",
        ),
        (
            "The charge_limit is 80 (high).",
            "The charge limit is 80 (high).",
        ),
        (
            "Uses 2 GB (can_close: true) (in total",
            "Uses 2 GB (in total",
        ),
        (
            "Snake_Game.exe uses my_app.exe",
            "Snake_Game.exe uses my_app.exe",
        ),
        (
            "Two apps (wallpaper_engine.exe, Discord) wait (idle (can_close=true) now)",
            "Two apps (wallpaper_engine.exe, Discord) wait (idle now)",
        ),
        (
            "Memory is full (ram_percent: 91), can_close=true",
            "Memory is full (ram percent: 91), can close=true",
        ),
        (
            r"Old files in D:\my_saves and C:/my_games",
            r"Old files in D:\my_saves and C:/my_games",
        ),
    ] {
        assert_eq!(plain_text(&raw.into(), 160).as_deref(), Some(want));
    }
}

/// The real transport and key store. Never used by tests.
pub use super::sys::{Live, key_saved, set_key};

#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    /// Replies from a script; records what was sent.
    pub struct Fake {
        pub key: bool,
        pub replies: Vec<Result<String, Fail>>,
        pub sent: Vec<String>,
    }
    impl Fake {
        pub fn new(replies: Vec<Result<String, Fail>>) -> Self {
            Self {
                key: true,
                replies,
                sent: Vec::new(),
            }
        }
    }
    impl Net for Fake {
        type Body = std::io::Cursor<Vec<u8>>;
        fn post(&mut self, endpoint: &str, json: &str) -> Result<Self::Body, Fail> {
            assert_eq!(endpoint, ENDPOINT);
            self.sent.push(json.into());
            if self.replies.is_empty() {
                return Err(Fail::Offline);
            }
            self.replies
                .remove(0)
                .map(|s| std::io::Cursor::new(s.into_bytes()))
        }
        fn has_key(&self) -> bool {
            self.key
        }
    }
    /// A Gemini reply wrapping `text`.
    pub fn reply(text: &str) -> Result<String, Fail> {
        Ok(serde_json::json!({"candidates":[{"content":{"parts":[{"text":text}]}}]}).to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;

    #[test]
    fn missing_key_sends_nothing() {
        let mut g = Gemini::new(Fake {
            key: false,
            ..Fake::new(vec![reply("ok")])
        });
        assert_eq!(g.unavailable(), Some(Problem::NoKey));
        assert_eq!(g.ask(None, "x", None, 8, true, 10), Err(Problem::NoKey));
        assert!(g.net.sent.is_empty());
        assert_eq!(g.test(), "Test failed: no key");
    }

    #[test]
    fn errors_map_like_v1() {
        let mut g = Gemini::new(Fake::new(vec![
            Err(Fail::Offline),
            Err(Fail::Status(403)),
            Err(Fail::Status(500)),
            Ok("not json".into()),
            Ok("x".repeat(LIMIT as usize + 1)),
            Err(Fail::Status(429)),
        ]));
        let ask = |g: &mut Gemini<Fake>| g.ask(Some("s"), "u", None, 8, false, 10);
        assert_eq!(ask(&mut g), Err(Problem::Offline));
        assert_eq!(ask(&mut g), Err(Problem::KeyRejected));
        assert_eq!(ask(&mut g), Err(Problem::Status(500)));
        assert_eq!(ask(&mut g), Err(Problem::Empty));
        assert_eq!(ask(&mut g), Err(Problem::Error));
        assert_eq!(ask(&mut g), Err(Problem::RateLimit));
        assert_eq!(ask(&mut g), Err(Problem::Paused));
        assert_eq!(g.net.sent.len(), 6);
    }

    #[test]
    fn search_refusal_pauses_only_search() {
        let mut g = Gemini::new(Fake::new(vec![Err(Fail::Status(429)), reply("ok")]));
        assert_eq!(g.ask_search("s", "u", 8, 10), Err(Problem::SearchRefused));
        assert!(g.search_paused() && !g.paused());
        assert_eq!(g.ask_search("s", "u", 8, 10), Err(Problem::SearchRefused));
        assert_eq!(g.ask(None, "u", None, 8, false, 10).as_deref(), Ok("ok"));
    }

    #[test]
    fn body_is_v1_shape_and_scrubbed() {
        let mut g = Gemini::new(Fake::new(vec![reply("ok")]));
        let _ = g.ask(
            Some("sys"),
            "mail a.b@example.com key AIzaSyD4fakefakefakefakefakefakefake9Q",
            Some("{}"),
            700,
            false,
            10,
        );
        let sent = &g.net.sent[0];
        assert!(
            !sent.contains("example.com") && !sent.contains("AIza"),
            "{sent}"
        );
        assert!(sent.starts_with("{\"systemInstruction\":{\"parts\":[{\"text\":\"sys\"}]},\"contents\":[{\"role\":\"user\""));
        assert!(sent.ends_with("\"generationConfig\":{\"maxOutputTokens\":700,\"temperature\":0.2,\"responseMimeType\":\"application/json\",\"responseSchema\":{}}}"));
        serde_json::from_str::<Value>(sent).expect("valid JSON");
    }

    #[test]
    fn sources_keep_plain_https_only() {
        let body = serde_json::json!({"candidates":[{"content":{"parts":[{"text":"a"},{"text":"b"}]},
            "groundingMetadata":{"groundingChunks":[
                {"web":{"uri":"https://a.example/x","title":" A "}},
                {"web":{"uri":"https://a.example/x","title":"dup"}},
                {"web":{"uri":"javascript:alert(1)","title":"bad"}},
                {"web":{"uri":"https://b.example/\"x","title":"quote"}}]}}]});
        let (text, src) = parse_reply(body.to_string().as_bytes()).expect("reply");
        assert_eq!(text, "ab");
        assert_eq!(
            src,
            vec![Source {
                uri: "https://a.example/x".into(),
                title: "A".into()
            }]
        );
    }
}
